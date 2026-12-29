use super::*;
use std::io::{BufReader, Read};

const MAX_BODY_BYTES: usize = 16_384;
const MAX_ROWS: usize = 32;
const ASK_NANOS: u64 = 45_000_000_000;

struct Prompt<'a> {
    model: &'a str,
    question: &'a str,
    answers: Answers<'a>,
}

enum Answers<'a> {
    YesNo,
    Choice(BTreeMap<&'a str, &'a str>),
}

enum Batch {
    Text(String),
    Rows(Vec<String>),
}

impl Batch {
    fn len(&self) -> usize {
        match self {
            Self::Text(_) => 1,
            Self::Rows(rows) => rows.len(),
        }
    }

    fn items(&self) -> impl Iterator<Item = (String, Option<&str>)> {
        (0..self.len()).map(move |i| match self {
            Self::Rows(rows) => (format!("r{}", i + 1), Some(rows[i].as_str())),
            Self::Text(_) => ("decision".to_owned(), None),
        })
    }
}

impl Prompt<'_> {
    fn body(&self, batch: &Batch) -> Vec<u8> {
        let mut questions = json!({});
        let mut rows = json!({});
        for (key, row) in batch.items() {
            let instructions = match row {
                Some(row) => {
                    rows[&key] = json!(row);
                    format!("{}\nAnswer for row {key} only.", self.question)
                }
                None => self.question.to_owned(),
            };
            questions[key] = match &self.answers {
                Answers::YesNo => json!({"type":"noul", "instructions": instructions}),
                Answers::Choice(criteria) => {
                    json!({"type":"choice", "instructions":instructions, "criteria":criteria})
                }
            };
        }
        let state = match batch {
            Batch::Text(text) => json!(text),
            Batch::Rows(_) => json!({"rows":rows}),
        };
        body(self.model, questions, state)
    }

    fn batches(&self, reader: impl Read) -> Result<Vec<Batch>, DecideError> {
        // Empty rows measure the whole envelope, including keys in the instructions.
        let mut capacities = Vec::new();
        for count in 1..=MAX_ROWS {
            let size = self.body(&Batch::Rows(vec![String::new(); count])).len();
            if size >= MAX_BODY_BYTES {
                break;
            }
            capacities.push(MAX_BODY_BYTES - size);
        }
        let limit = *capacities.first().ok_or(DecideError::LongPrompt)?;
        let mut input = BufReader::new(reader).bytes();
        let mut batches = Vec::new();
        let mut batch = Vec::new();
        let (mut rows, mut requests, mut first) = (0, 0, 0);
        let (mut count, mut used) = (0, 0);
        while let Some((row, bytes)) = read_row(&mut input, rows + 1, limit)? {
            rows += 1;
            if count == 0 || capacities.get(count).is_none_or(|cap| used + bytes > *cap) {
                requests += 1;
                count = 0;
                used = 0;
                if !batch.is_empty() {
                    batches.push(Batch::Rows(std::mem::take(&mut batch)));
                }
            }
            count += 1;
            used += bytes;
            if requests <= MAX_REQUESTS {
                first += 1;
                batch.push(row);
            }
        }
        if rows == 0 {
            return Err(DecideError::NoRows);
        }
        if requests > MAX_REQUESTS {
            return Err(DecideError::TooManyRequests {
                rows,
                requests,
                first,
            });
        }
        batches.push(Batch::Rows(batch));
        Ok(batches)
    }

    fn decision(&self, answer: &Value, model: &str) -> Result<Decision, DecideError> {
        let kind = answer["type"].as_str();
        if kind == Some("refusal") {
            return Ok(Decision::Refusal {
                refused: true,
                reason: "the model declined this row",
                backend: ASK_BACKEND.to_owned(),
                model: model.to_owned(),
            });
        }
        match &self.answers {
            Answers::YesNo if kind == Some("noul") => {
                let yes = answer["noul"]
                    .as_f64()
                    .filter(|p| (0.0..=1.0).contains(p))
                    .ok_or(DecideError::InvalidResponse)?;
                let no = ((1.0 - yes) * 1_000_000.0).round() / 1_000_000.0;
                Ok(Decision::Success {
                    choice: if yes >= 0.5 { "yes" } else { "no" }.to_owned(),
                    probabilities: Some(BTreeMap::from([
                        ("yes".to_owned(), yes),
                        ("no".to_owned(), no),
                    ])),
                    backend: ASK_BACKEND.to_owned(),
                    model: model.to_owned(),
                })
            }
            Answers::Choice(criteria) => {
                let tolerance = TOLERANCE.max(0.005 * criteria.len() as f64) + 1e-9;
                choice(answer, criteria, ASK_BACKEND, model, false, tolerance)
            }
            Answers::YesNo => Err(DecideError::InvalidResponse),
        }
    }

    fn answers(&self, batch: &Batch, wire: Value) -> Result<Vec<Decision>, DecideError> {
        let model = wire["model"]
            .as_str()
            .filter(|name| resolved_model(self.model, name))
            .ok_or(DecideError::InvalidResponse)?;
        batch
            .items()
            .map(|(key, _)| self.decision(&wire["answers"][key], model))
            .collect()
    }
}

fn resolved_model(requested: &str, resolved: &str) -> bool {
    let matches = |name: &str| {
        resolved == name
            || resolved
                .strip_prefix(name)
                .and_then(|s| s.strip_prefix('-'))
                .is_some_and(|date| date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()))
    };
    matches(requested) || requested.strip_suffix(":free").is_some_and(matches)
}

fn read_row(
    input: &mut impl Iterator<Item = io::Result<u8>>,
    number: usize,
    limit: usize,
) -> Result<Option<(String, usize)>, DecideError> {
    let mut row = Vec::new();
    let mut bytes = 0;
    loop {
        let byte = input
            .next()
            .transpose()
            .map_err(|e| DecideError::Read(e.kind()))?;
        match byte {
            None if row.is_empty() => return Ok(None),
            None => break,
            Some(b'\n') => {
                if row.last() == Some(&b'\r') {
                    row.pop();
                    bytes -= 2;
                }
                break;
            }
            Some(b) => {
                // Count JSON escapes as we read, leaving room for a possible CRLF.
                bytes += match b {
                    b'"' | b'\\' | b'\r' | b'\t' | 8 | 12 => 2,
                    0..=31 => 6,
                    _ => 1,
                };
                if bytes > limit && !(b == b'\r' && bytes <= limit + 2) {
                    return Err(DecideError::LongRow(number));
                }
                row.push(b);
            }
        }
    }
    if bytes > limit {
        return Err(DecideError::LongRow(number));
    }
    let text = String::from_utf8(row).map_err(|_| DecideError::InvalidUtf8(number))?;
    if text.trim().is_empty() {
        return Err(DecideError::EmptyRow(number));
    }
    Ok(Some((text, bytes)))
}

fn print_line(
    decision: &Decision,
    row: Option<&str>,
    out: &mut impl Write,
) -> Result<(), DecideError> {
    let mut line = serde_json::to_vec(decision).map_err(|_| DecideError::InvalidResponse)?;
    if let Some(row) = row {
        line.pop();
        line.extend_from_slice(b",\"row\":");
        // Parsing into Value would change number spellings and round large integers.
        if row.trim_start().starts_with('{')
            && serde_json::from_str::<serde::de::IgnoredAny>(row).is_ok()
        {
            line.extend_from_slice(row.as_bytes());
        } else {
            serde_json::to_writer(&mut line, row).map_err(|_| DecideError::InvalidResponse)?;
        }
        line.push(b'}');
    }
    line.push(b'\n');
    out.write_all(&line)
        .map_err(|e| DecideError::Write(e.kind()))
}

pub(super) fn ask<R: Read>(
    input: AskInput,
    base: Base,
    stdin: impl FnOnce() -> Option<R>,
    now: impl Fn() -> u64,
    mut send: impl FnMut(Request) -> Result<Response, HttpError>,
    out: &mut impl Write,
) -> Result<(), DecideError> {
    let start = now();
    if input.backend != ASK_BACKEND {
        return Err(DecideError::InvalidInput);
    }
    if !exact_model(&input.model) {
        return Err(DecideError::InvalidModel);
    }
    let mut errors = InputErrors::default();
    if input.question.trim().is_empty() {
        errors.issues.push(InputIssue::BlankQuestion);
    }
    if input.text.as_ref().is_some_and(|t| t.trim().is_empty()) {
        errors.issues.push(InputIssue::BlankText);
    }
    let criteria = errors.criteria(
        LabelField::Answers,
        input
            .answers
            .iter()
            .map(|answer| match answer.split_once('=') {
                Some((label, "")) => (label, label),
                Some(pair) => pair,
                None => (answer.as_str(), answer.as_str()),
            }),
    )?;
    let prompt = Prompt {
        model: &input.model,
        question: &input.question,
        answers: if criteria.is_empty() {
            Answers::YesNo
        } else {
            Answers::Choice(criteria)
        },
    };
    let batches = match input.text {
        Some(text) => {
            if prompt.body(&Batch::Text(String::new())).len() >= MAX_BODY_BYTES {
                return Err(DecideError::LongPrompt);
            }
            let batch = Batch::Text(text);
            if prompt.body(&batch).len() > MAX_BODY_BYTES {
                return Err(DecideError::LongText);
            }
            vec![batch]
        }
        None => prompt.batches(stdin().ok_or(DecideError::NoRows)?)?,
    };
    let total = batches.iter().map(Batch::len).sum();
    let mut printed = 0;
    let mut declined = None;
    for batch in batches {
        let body = prompt.body(&batch);
        let result = if now().saturating_sub(start) >= ASK_NANOS {
            Err(DecideError::Timeout)
        } else {
            post(&base, body, &mut send).and_then(|wire| prompt.answers(&batch, wire))
        };
        let decisions = result.map_err(|cause| match batch {
            Batch::Text(_) => cause,
            Batch::Rows(_) => DecideError::Stopped {
                cause: Box::new(cause),
                printed,
                total,
            },
        })?;
        for (decision, (_, row)) in decisions.iter().zip(batch.items()) {
            print_line(decision, row, out)?;
            printed += 1;
            if let Decision::Refusal { .. } = decision {
                declined.get_or_insert(DecideError::Declined(row.map(|_| printed)));
            }
        }
    }
    declined.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests;
