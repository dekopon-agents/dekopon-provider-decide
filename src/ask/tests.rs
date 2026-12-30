use super::*;
use std::cell::Cell;

fn input() -> AskInput {
    AskInput {
        backend: "openrouter".into(),
        model: JEV.into(),
        question: "Ready?".into(),
        answers: vec![],
        text: None,
    }
}

fn reply(model: &str, answers: Value) -> Response {
    Response {
        status: 200,
        headers: vec![],
        body: json!({"model":model, "answers":answers})
            .to_string()
            .into_bytes(),
    }
}

fn yes(count: usize) -> Response {
    let mut answers = json!({});
    for i in 1..=count {
        answers[format!("r{i}")] = json!({"type":"noul","noul":0.8});
    }
    reply(JEV, answers)
}

#[test]
fn native_busy_second_request_leaves_32_lines_and_no_retry() {
    let rows = (1..=40).map(|i| format!("row {i}\n")).collect::<String>();
    let mut calls = 0;
    let mut output = Vec::new();
    let mut send = |request: Request| {
        calls += 1;
        assert!(request.body.len() <= 16_384);
        assert_eq!(request.method, "POST");
        assert_eq!(request.uri, "https://openrouter.ai/api/v1/decisions");
        assert!(
            request
                .headers
                .iter()
                .all(|h| !h.name.eq_ignore_ascii_case("authorization"))
        );
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["model"], JEV);
        let count = if calls == 1 { 32 } else { 8 };
        assert_eq!(body["questions"].as_object().unwrap().len(), count);
        assert_eq!(
            body["state"],
            "Each question carries its own row. Judge each row alone."
        );
        assert_eq!(
            body["provider"],
            json!({"zdr":true,"data_collection":"deny"})
        );
        for n in 1..=count {
            let row = (calls - 1) * 32 + n;
            assert_eq!(
                body["questions"][format!("r{n}")],
                json!({"type":"noul","instructions":format!("Ready?\nThe row: row {row}")})
            );
        }
        Ok(if calls == 1 {
            yes(count)
        } else {
            Response {
                status: 429,
                headers: vec![],
                body: vec![],
            }
        })
    };
    let failure = ask(
        input(),
        OPENROUTER,
        || Some(rows.as_bytes()),
        || 0,
        &mut send,
        &mut output,
    )
    .unwrap_err();
    assert_eq!(calls, 2);
    assert_eq!(failure.code().status().get(), 75);
    assert!(matches!(
        &failure,
        DecideError::Stopped { cause, printed: 32, total: 40 }
            if matches!(**cause, DecideError::Throttled(..))
    ));
    assert_eq!(
        failure.to_string(),
        "OpenRouter answered 429. Try again later. 32 of 40 rows are printed: start again at row 33"
    );
    let stdout = String::from_utf8(output).unwrap();
    assert_eq!(stdout.lines().count(), 32);
    for (i, line) in stdout.lines().enumerate() {
        assert_eq!(
            serde_json::from_str::<Value>(line).unwrap()["row"],
            format!("row {}", i + 1)
        );
    }
}

#[test]
fn native_deadline_includes_input_and_stops_before_each_send() {
    for expected in [0, 1] {
        let clock = Cell::new(500);
        let mut calls = 0;
        let mut output = Vec::new();
        let rows = "item\n".repeat(33);
        let failure = ask(
            input(),
            OPENROUTER,
            || {
                if expected == 0 {
                    clock.set(45_000_000_500);
                }
                Some(rows.as_bytes())
            },
            || clock.get(),
            |_| {
                calls += 1;
                clock.set(45_000_000_500);
                Ok(yes(32))
            },
            &mut output,
        )
        .unwrap_err();
        assert_eq!(calls, expected);
        let printed = 32 * expected;
        assert_eq!(String::from_utf8(output).unwrap().lines().count(), printed);
        assert_eq!(failure.code().status().get(), 124);
        assert_eq!(
            failure,
            DecideError::Stopped {
                cause: Box::new(DecideError::Timeout),
                printed,
                total: 33
            }
        );
        assert_eq!(
            failure.to_string(),
            format!(
                "decision request timed out. {printed} of 33 rows are printed: start again at row {}",
                printed + 1
            )
        );
    }
}

#[test]
fn native_invalid_model_or_answer_fails_the_whole_batch() {
    let model = "liquid/d1.3";
    let good = json!({"type":"choice","choice":"choice"});
    for (resolved, second) in [
        ("liquid/d1.3-ultra-20261130", good.clone()),
        ("liquid/d1.3-2026113x", good.clone()),
        (model, json!({"type":"choice","choice":"unknown"})),
        (
            model,
            json!({"type":"choice","choice":"choice","probabilities":{"choice":1.0}}),
        ),
        (
            model,
            json!({"type":"choice","choice":"choice","probabilities":{"choice":0.8,"refusal":0.1}}),
        ),
        (
            model,
            json!({"type":"choice","choice":"choice","probabilities":{"choice":1.1,"refusal":-0.1}}),
        ),
        (model, json!({"type":"noul","noul":0.5})),
        (model, Value::Null),
    ] {
        let mut output = Vec::new();
        let failure = ask(
            AskInput {
                model: model.into(),
                answers: vec!["choice".into(), "refusal".into()],
                ..input()
            },
            OPENROUTER,
            || Some("one\ntwo".as_bytes()),
            || 0,
            |_| Ok(reply(resolved, json!({"r1":good,"r2":second}))),
            &mut output,
        )
        .unwrap_err();
        assert!(output.is_empty());
        assert_eq!(failure.code().status().get(), 1);
        assert_eq!(
            failure,
            DecideError::Stopped {
                cause: Box::new(DecideError::InvalidResponse),
                printed: 0,
                total: 2
            }
        );
    }
}

#[test]
fn native_text_never_opens_stdin_or_gives_restart_advice() {
    let mut output = Vec::new();
    let send = |request: Request| {
        assert_eq!(
            serde_json::from_slice::<Value>(&request.body).unwrap(),
            json!({
                "model":JEV, "state":"one","questions":{"decision":{"type":"noul","instructions":"Ready?"}},
                "provider":{"zdr":true,"data_collection":"deny"}
            })
        );
        Ok(reply(JEV, json!({"decision":{"type":"noul","noul":1.1}})))
    };
    let failure = ask(
        AskInput {
            text: Some("one".into()),
            ..input()
        },
        OPENROUTER,
        || -> Option<io::Empty> { panic!("read stdin") },
        || 0,
        send,
        &mut output,
    )
    .unwrap_err();
    assert!(output.is_empty());
    assert_eq!(failure, DecideError::InvalidResponse);
}

#[test]
fn native_packing_matches_serialized_bytes_and_stops_on_oversize() {
    let prompt = Prompt {
        model: JEV,
        question: "Ready?",
        answers: Answers::YesNo,
    };
    let mut row: String = (0..=127).filter(|b| *b != b'\n').map(char::from).collect();
    row.push_str("é🍐");
    let batch = Batch::Rows(vec![row.clone(), "x".into()]);
    let extra = 16_384 - prompt.body(&batch).len();
    row.push_str(&"a".repeat(extra));
    let text = format!("{row}\r\nx\ny");
    for cut in (0..=133).chain(row.len()..=text.len()) {
        let (left, right) = text.as_bytes().split_at(cut);
        let batches = prompt.batches(left.chain(right)).unwrap();
        assert_eq!(batches.len(), 2);
        let first = prompt.body(&batches[0]);
        assert_eq!(first.len(), 16_384);
        assert_eq!(
            serde_json::from_slice::<Value>(&first).unwrap()["questions"],
            json!({
                "r1":{"type":"noul","instructions":format!("Ready?\nThe row: {row}")},
                "r2":{"type":"noul","instructions":"Ready?\nThe row: x"}
            })
        );
        assert_eq!(batches[1].items().next().unwrap().1, Some("y"));
    }
    let mut bytes = std::iter::repeat_n(b'"', 9)
        .map(Ok)
        .chain(std::iter::once_with(|| panic!("read past limit")));
    assert_eq!(read_row(&mut bytes, 1, 16), Err(DecideError::LongRow(1)));
    assert_eq!(
        read_row(&mut [Ok(255)].into_iter(), 1, 16),
        Err(DecideError::InvalidUtf8(1))
    );
}

#[test]
fn native_request_count_includes_discarded_batches_and_repeats_prompt_cost() {
    let mut input = input();
    input.answers = vec![format!("yes={}", "x".repeat(480)), "no".into()];
    let rows = "a\n".repeat(1000);
    let error = ask(
        input,
        OPENROUTER,
        || Some(rows.as_bytes()),
        || 0,
        |_| panic!("sent before validation"),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert_eq!(
        error,
        DecideError::TooManyRequests {
            rows: 1000,
            requests: 36,
            first: 896
        }
    );
    assert_eq!(
        error.to_string(),
        "1,000 rows need 36 requests and one command may send 32. Send rows 1 to 896 first, then the rest"
    );
}

#[test]
fn native_oversized_criteria_do_not_blame_a_row() {
    let request = AskInput {
        answers: vec!["a".into(), format!("b={}", "\\".repeat(8192))],
        ..input()
    };
    let result = ask(
        request,
        OPENROUTER,
        || Some("first".as_bytes()),
        || 0,
        |_| panic!("sent before validation"),
        &mut Vec::new(),
    );
    assert_eq!(result, Err(DecideError::LongPrompt));
}

#[test]
fn native_decline_does_not_stop_later_requests() {
    let rows = "item\n".repeat(33);
    let mut calls = 0;
    let mut output = Vec::new();
    let result = ask(
        input(),
        OPENROUTER,
        || Some(rows.as_bytes()),
        || 0,
        |_| {
            calls += 1;
            let mut answer = yes(if calls == 1 { 32 } else { 1 });
            if calls == 1 {
                let mut wire: Value = serde_json::from_slice(&answer.body).unwrap();
                wire["answers"]["r17"] = json!({"type":"refusal"});
                answer.body = serde_json::to_vec(&wire).unwrap();
            }
            Ok(answer)
        },
        &mut output,
    );
    assert_eq!(calls, 2);
    assert_eq!(result, Err(DecideError::Declined(Some(17))));
    let stdout = String::from_utf8(output).unwrap();
    assert_eq!(stdout.lines().count(), 33);
    assert_eq!(
        serde_json::from_str::<Value>(stdout.lines().last().unwrap()).unwrap()["choice"],
        "yes"
    );
}
