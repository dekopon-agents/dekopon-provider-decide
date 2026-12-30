mod ask;

use ask::ask;
use clap::{Parser, Subcommand};
use dekopon_provider_sdk::provider::endpoint::Base;
use dekopon_provider_sdk::provider::{
    Capability, Code, Failure, Http, Monotonic, Proposal, Provider, Settings, Stdout, Usage, stdin,
};
use dekopon_provider_sdk::provider::{Header, HttpError, HttpErrorCode, Request, Response};
use dekopon_provider_sdk::{EffectKind, RiskLevel};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Write};

const OPENROUTER: Base = Base::from_static("https://openrouter.ai");
const LUNA: &str = "openai/gpt-6-luna-decisions";
const JEV: &str = "typesafe/jev-1.13";
const MAX_RECORDS: usize = 256;
const MAX_LABELS: usize = 32;
const MAX_LABEL_BYTES: usize = 128;
const ASK_BACKEND: &str = "openrouter";
const ASK_DEFAULT: &str = "typesafe/jev-1.16";
const MAX_REQUESTS: usize = 32;
const EXACT_MODEL: &str = "use an exact --model name such as typesafe/jev-1.13";
const NEED_INPUT: &str = "pipe rows to decide ask or give --text";
const TOLERANCE: f64 = 0.01;
const EXIT_HELP: &str = "Exit 75: busy or rate limited; stderr gives the wait when the service named one. Exit 124: time ran out.";
const CHOOSE_EXAMPLE: &str = r#"Example:
  decide choose '{"backend":"openrouter-jev","model":"typesafe/jev-1.13","evidence":[{"tool":"bash","outcome":"failure","ageMs":17,"bytes":512,"pinned":false}],"labels":["retry","stop"],"requireProbabilities":false}'

One request sends recorded tool facts and labels to OpenRouter. No free text is accepted.
The choice is advice, never a permission."#;
const ASK_HELP: &str = r#"Judge each line of a list, yes or no by default. Each answer is advice.

  gh pr list -R owner/repo --json number,title --jq '.[]' \
    | decide ask --question "Would somebody using the app notice this change?" > judged || status=$?
  jq -r 'select(.probabilities[.choice]? >= 0.9) | .row.number' < judged
  jq -c 'select((.probabilities[.choice]? // 0) < 0.9) | .row' < judged
  exit "${status:-0}"

The first jq prints numbers for confident answers either way. The second prints rows to review.
Each JSON line has choice or refused, backend, model, the original row and probabilities when
available. Each row is judged from its own words.
Include the full text of each row. With shorter excerpts, confident answers are wrong more often.
Use jq or grep to count, match exactly or compare rows. Up to 32 OpenRouter requests carry
up to 32 rows and 16,384 bytes each.

Use --text to ignore a pipe and get one answer without a row field.
  decide ask --question "What does this need?" --answer reply --answer wait="Can wait" --text "$message"

--model takes an exact name from https://openrouter.ai/api/v1/models?output_modalities=decisions
The operator's policy decides which models are allowed. OpenRouter is asked to use only a
vendor that promises not to keep the text. OpenAI's vendor may keep any text, flagged or not,
to look for abuse despite that request.

Exit 0: every row has an answer.
Exit 1: declined rows say refused, or a request failed. Check stderr.
Exit 2: invalid input. Nothing was sent.
Exit 75: busy or rate limited. Check stderr for a wait.
Exit 124: time ran out. No new request starts after 45 seconds.
After a failed request restart at the first unprinted row."#;

#[derive(Parser)]
#[command(name = "decide", version, subcommand_required = true, after_help = ASK_HELP)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Choose a label for recorded tool facts, from one JSON request
    #[command(after_help = format!("{CHOOSE_EXAMPLE}\n{EXIT_HELP}"))]
    Choose { request: String },
    /// Judge piped rows or one --text with OpenRouter, yes or no or one of your labels
    #[command(after_help = ASK_HELP)]
    Ask(AskArgs),
}

#[derive(clap::Args)]
struct AskArgs {
    /// Ask this question about each row
    #[arg(long, allow_hyphen_values = true)]
    question: String,
    /// Give 2 to 32 labels of 1 to 128 ASCII letters, digits, '-', '_' or '.', or omit for yes or no
    #[arg(
        long = "answer",
        value_name = "LABEL[=MEANING]",
        allow_hyphen_values = true
    )]
    answers: Vec<String>,
    /// Send this text to OpenRouter with the question and ignore stdin
    #[arg(long, allow_hyphen_values = true)]
    text: Option<String>,
    /// Exact decision model. See the list, policy and retention notes below
    #[arg(long, default_value = ASK_DEFAULT)]
    model: String,
}

fn exact_model(name: &str) -> bool {
    !name.starts_with('~')
        && !name.contains(char::is_whitespace)
        && name
            .split_once('/')
            .is_some_and(|(vendor, model)| !vendor.is_empty() && !model.is_empty())
}

pub struct Decide;

impl Provider for Decide {
    const ID: &'static str = "decide";
    const COMMAND_WORDS: &'static [&'static str] = &["decide"];
    const DESCRIPTION: &'static str =
        "Judge rows or choose an advisory label via OpenRouter Decisions";
    type Args = Args;
    type Capabilities = (Choose, Ask);

    fn propose(args: Args, stdin_piped: bool) -> Result<Proposal<Self>, Usage> {
        match args.action {
            Action::Choose { request } => {
                let input = serde_json::from_str(&request).map_err(|error| {
                    // A field error can precede broken syntax later in the request.
                    if error.is_data()
                        && serde_json::from_str::<serde::de::IgnoredAny>(&request).is_ok()
                    {
                        Usage::new(format!(
                            "decide choose: expected an object with backend, model, evidence (1 to {MAX_RECORDS} records), labels and requireProbabilities. See the example in decide choose --help"
                        ))
                    } else {
                        Usage::new("decide choose: invalid JSON. See the example in decide choose --help")
                    }
                })?;
                Ok(Proposal::to::<Choose>(input))
            }
            Action::Ask(AskArgs {
                question,
                answers,
                text,
                model,
            }) => {
                if !exact_model(&model) {
                    return Err(Usage::new(EXACT_MODEL));
                }
                if text.is_none() && !stdin_piped {
                    return Err(Usage::new(NEED_INPUT));
                }
                Ok(Proposal::to::<Ask>(AskInput {
                    backend: ASK_BACKEND.to_owned(),
                    model,
                    question,
                    answers,
                    text,
                }))
            }
        }
    }
}

#[allow(unsafe_code)]
mod export {
    dekopon_provider_sdk::export!(super::Decide);
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecideSettings {
    #[serde(default = "default_base")]
    base_url: Base,
}

fn default_base() -> Base {
    OPENROUTER
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChooseInput {
    backend: String,
    model: String,
    evidence: Vec<Record>,
    labels: Vec<String>,
    require_probabilities: bool,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AskInput {
    backend: String,
    model: String,
    question: String,
    answers: Vec<String>,
    text: Option<String>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Record {
    tool: Tool,
    outcome: Outcome,
    exit_status: Option<u8>,
    age_ms: u64,
    bytes: u64,
    pinned: bool,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Tool {
    Bash,
    #[serde(rename = "none")]
    Absent,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Success,
    Failure,
    #[serde(rename = "none")]
    Absent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecideError {
    InvalidInput,
    InvalidModel,
    NoRows,
    EmptyRow(usize),
    LongRow(usize),
    InvalidUtf8(usize),
    Read(io::ErrorKind),
    Write(io::ErrorKind),
    LongPrompt,
    LongText,
    TooManyRequests {
        rows: usize,
        requests: usize,
        first: usize,
    },
    Declined(Option<usize>),
    Stopped {
        cause: Box<Self>,
        printed: usize,
        total: usize,
    },
    InvalidFields(InputErrors),
    UnsupportedProfile,
    InvalidResponse,
    Transport(HttpErrorCode),
    Denied,
    Timeout,
    KeyRefused(OpenRouterError),
    InsufficientCredits(OpenRouterError),
    Rejected(OpenRouterError),
    Throttled(OpenRouterError, Option<String>),
    Budget,
    NoZeroRetentionVendor,
    Unavailable(OpenRouterError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenRouterError {
    status: u16,
    reason: Option<String>,
}

impl fmt::Display for OpenRouterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OpenRouter answered {}", self.status)?;
        if let Some(reason) = &self.reason {
            write!(f, ": {reason}")?;
        }
        Ok(())
    }
}

fn grouped(value: usize) -> String {
    if value < 1000 {
        value.to_string()
    } else {
        format!("{},{:03}", grouped(value / 1000), value % 1000)
    }
}

impl fmt::Display for DecideError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidModel => EXACT_MODEL,
            Self::NoRows => NEED_INPUT,
            Self::EmptyRow(row) => return write!(f, "row {row} is empty"),
            Self::LongRow(row) => return write!(f, "row {row} is too long: with the question it has to fit in 16,384 bytes"),
            Self::InvalidUtf8(row) => return write!(f, "row {row} must be UTF-8"),
            Self::Read(kind) => return write!(f, "could not read stdin ({kind})"),
            Self::Write(kind) => return write!(f, "could not write the decision ({kind})"),
            Self::LongPrompt => "shorten the question or answers to fit in 16,384 bytes",
            Self::LongText => "shorten --text to fit with the question and answers in 16,384 bytes",
            Self::TooManyRequests { rows, requests, first } => return write!(f, "{} rows need {requests} requests and one command may send {MAX_REQUESTS}. Send rows 1 to {first} first, then the rest", grouped(*rows)),
            Self::Declined(Some(row)) => return write!(f, "the model declined row {row}. Every row is printed, and those say refused"),
            Self::Declined(None) => "the model declined this text",
            Self::Stopped { cause, printed, total } => return write!(f, "{cause}. {printed} of {total} rows are printed: start again at row {}", printed + 1),
            Self::InvalidInput => "invalid decision input",
            Self::InvalidFields(errors) => return errors.fmt(f),
            Self::UnsupportedProfile => "unsupported decision profile",
            Self::InvalidResponse => "invalid decision response",
            Self::Transport(code @ (HttpErrorCode::Protocol | HttpErrorCode::Internal)) => {
                return write!(f, "the connection to OpenRouter failed ({code})");
            }
            Self::Transport(code) => return write!(f, "OpenRouter couldn't be reached ({code})"),
            Self::Denied => "decision egress denied",
            Self::Timeout => "decision request timed out",
            Self::KeyRefused(error) => return write!(f, "{error}. The key was refused: ask the operator"),
            Self::InsufficientCredits(error) => return write!(f, "{error}. The credits are spent: ask the operator"),
            Self::Rejected(error) => return error.fmt(f),
            Self::Throttled(error, Some(wait)) => return write!(f, "{error}. Try again after {wait}"),
            Self::Throttled(error, None) => return write!(f, "{error}. Try again later"),
            Self::Budget => "decision invocation budget exhausted",
            Self::NoZeroRetentionVendor => {
                "OpenRouter answered 404: it offered no vendor that promises not to keep the text; if this repeats, ask the operator to check the model and baseUrl"
            }
            Self::Unavailable(error) => return write!(f, "{error}. Trying again later may help"),
        })
    }
}

impl Failure for DecideError {
    fn code(&self) -> Code {
        match self {
            Self::Stopped { cause, .. } => cause.code(),
            Self::Declined(_) => Code::new("declined"),
            Self::Read(_) | Self::Write(_) => Code::new("stream-failed"),
            Self::InvalidModel
            | Self::NoRows
            | Self::EmptyRow(_)
            | Self::LongRow(_)
            | Self::InvalidUtf8(_)
            | Self::LongPrompt
            | Self::LongText
            | Self::TooManyRequests { .. }
            | Self::InvalidInput
            | Self::InvalidFields(_) => Code::INVALID_INPUT,
            Self::UnsupportedProfile => Code::new("unsupported-profile"),
            Self::InvalidResponse => Code::new("invalid-response"),
            Self::Transport(_) => Code::new("http-failed"),
            Self::Denied => Code::new("egress-denied"),
            Self::Timeout => Code::new("timeout").exiting(124),
            Self::KeyRefused(_) => Code::new("key-refused"),
            Self::InsufficientCredits(_) => Code::new("insufficient-credits"),
            Self::Rejected(_) => Code::new("rejected"),
            Self::Throttled(..) => Code::new("throttled").exiting(75),
            Self::Budget => Code::new("budget-exhausted"),
            Self::NoZeroRetentionVendor => Code::new("no-zero-retention-vendor"),
            Self::Unavailable(_) => Code::new("unavailable"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputErrors {
    issues: Vec<InputIssue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputIssue {
    EvidenceCount,
    BlankQuestion,
    BlankText,
    Count(LabelField),
    Duplicate(LabelField),
    InvalidLabel(LabelField),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LabelField {
    Answers,
    Labels,
}

impl fmt::Display for LabelField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Answers => "--answer",
            Self::Labels => "labels",
        })
    }
}

impl fmt::Display for InputErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, issue) in self.issues.iter().enumerate() {
            if index != 0 {
                writeln!(f)?;
            }
            match issue {
                InputIssue::EvidenceCount => {
                    write!(f, "evidence must contain 1 to {MAX_RECORDS} records")
                }
                InputIssue::BlankQuestion => f.write_str("--question must not be blank"),
                InputIssue::BlankText => f.write_str("--text must not be blank"),
                InputIssue::Count(field) => write!(f, "{field}: supply 2 to {MAX_LABELS} values"),
                InputIssue::Duplicate(field) => write!(f, "{field}: remove duplicate values"),
                InputIssue::InvalidLabel(field) => write!(
                    f,
                    "{field}: use 1 to {MAX_LABEL_BYTES} ASCII letters, digits, '-', '_' or '.' per value"
                ),
            }?;
        }
        Ok(())
    }
}

impl InputErrors {
    fn criteria<'a>(
        mut self,
        field: LabelField,
        pairs: impl ExactSizeIterator<Item = (&'a str, &'a str)>,
    ) -> Result<BTreeMap<&'a str, &'a str>, DecideError> {
        let count = pairs.len();
        if !(field == LabelField::Answers && count == 0) && !(2..=MAX_LABELS).contains(&count) {
            self.issues.push(InputIssue::Count(field));
        }
        let criteria: BTreeMap<_, _> = pairs.collect();
        if criteria.len() != count {
            self.issues.push(InputIssue::Duplicate(field));
        }
        if criteria.keys().any(|label| {
            label.is_empty()
                || label.len() > MAX_LABEL_BYTES
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        }) {
            self.issues.push(InputIssue::InvalidLabel(field));
        }
        if self.issues.is_empty() {
            Ok(criteria)
        } else {
            Err(DecideError::InvalidFields(self))
        }
    }
}

pub struct Choose;

impl Capability for Choose {
    type Provider = Decide;
    const NAME: &'static str = "choose";
    const DESCRIPTION: &'static str =
        "Choose one offered label from bounded metadata; advisory only";
    const EFFECT: EffectKind = EffectKind::ReadOnly;
    const RISK: RiskLevel = RiskLevel::Low;
    type Input = ChooseInput;
    type Needs = (Settings<DecideSettings>, Http);
    type Error = DecideError;

    fn run(
        input: Self::Input,
        (settings, http): Self::Needs,
        out: &mut Stdout,
    ) -> Result<(), Self::Error> {
        let result = choose(input, settings.into_inner().base_url, &mut |request| {
            http.send(request)
        })?;
        print(&result, out)
    }
}

pub struct Ask;

impl Capability for Ask {
    type Provider = Decide;
    const NAME: &'static str = "ask";
    const DESCRIPTION: &'static str = ASK_HELP;
    const EFFECT: EffectKind = EffectKind::ReadOnly;
    const RISK: RiskLevel = RiskLevel::Low;
    type Input = AskInput;
    type Needs = (Settings<DecideSettings>, Http, Monotonic);
    type Error = DecideError;

    fn run(
        input: Self::Input,
        (settings, http, clock): Self::Needs,
        out: &mut Stdout,
    ) -> Result<(), Self::Error> {
        ask(
            input,
            settings.into_inner().base_url,
            stdin,
            || clock.now_nanos(),
            |request| http.send(request),
            out,
        )
    }
}

fn print(decision: &Decision, out: &mut Stdout) -> Result<(), DecideError> {
    serde_json::to_writer(&mut *out, decision).map_err(|_| DecideError::InvalidResponse)?;
    out.write_all(b"\n")
        .map_err(|_| DecideError::InvalidResponse)
}

#[derive(Serialize)]
#[serde(untagged)]
enum Decision {
    Success {
        choice: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        probabilities: Option<BTreeMap<String, f64>>,
        backend: String,
        model: String,
    },
    Refusal {
        refused: bool,
        reason: &'static str,
        backend: String,
        model: String,
    },
}

fn choose(
    input: ChooseInput,
    base: Base,
    send: &mut impl FnMut(Request) -> Result<Response, HttpError>,
) -> Result<Decision, DecideError> {
    let mut errors = InputErrors::default();
    if input.evidence.is_empty() || input.evidence.len() > MAX_RECORDS {
        errors.issues.push(InputIssue::EvidenceCount);
    }
    let criteria = errors.criteria(
        LabelField::Labels,
        input
            .labels
            .iter()
            .map(|label| (label.as_str(), label.as_str())),
    )?;
    let capable = match (input.backend.as_str(), input.model.as_str()) {
        ("openrouter-luna", LUNA) => false,
        ("openrouter-jev", JEV) => true,
        _ => return Err(DecideError::UnsupportedProfile),
    };
    if input.require_probabilities && !capable {
        return Ok(Decision::Refusal {
            refused: true,
            reason: "probability support for this model is unverified, so nothing was sent",
            backend: input.backend,
            model: input.model,
        });
    }
    let body = body(
        &input.model,
        json!({"decision": {
            "type":"choice", "instructions":"Choose the best matching label for the supplied evidence.", "criteria":criteria
        }}),
        json!({"records":input.evidence}),
    );
    let wire = post(&base, body, send)?;
    let resolved = wire["model"].as_str().ok_or(DecideError::InvalidResponse)?;
    if resolved.len() > 128
        || (resolved != input.model && !resolved.starts_with(&format!("{}-", input.model)))
    {
        return Err(DecideError::InvalidResponse);
    }
    choice(
        &wire["answers"]["decision"],
        &criteria,
        &input.backend,
        resolved,
        input.require_probabilities,
        TOLERANCE,
    )
}

fn body(model: &str, questions: Value, state: Value) -> Vec<u8> {
    json!({
        "model": model,
        "provider": {"zdr": true, "data_collection": "deny"},
        "questions": questions,
        "state": state,
    })
    .to_string()
    .into_bytes()
}

fn post(
    base: &Base,
    body: Vec<u8>,
    send: &mut impl FnMut(Request) -> Result<Response, HttpError>,
) -> Result<Value, DecideError> {
    let uri = base
        .join("/api/v1/decisions")
        .map_err(|_| DecideError::InvalidInput)?;
    let request = Request::new("POST", uri)
        .map_err(|_| DecideError::InvalidInput)?
        .with_header(
            Header::text("content-type", "application/json")
                .map_err(|_| DecideError::InvalidInput)?,
        )
        .with_body(body);
    let response = send(request).map_err(http_error)?;
    match response.status {
        200..=299 => (),
        404 => return Err(DecideError::NoZeroRetentionVendor),
        _ => return Err(status_error(&response)),
    }
    serde_json::from_slice(&response.body).map_err(|_| DecideError::InvalidResponse)
}

fn choice(
    answer: &Value,
    criteria: &BTreeMap<&str, &str>,
    backend: &str,
    resolved: &str,
    require_probabilities: bool,
    tolerance: f64,
) -> Result<Decision, DecideError> {
    if answer.get("type").and_then(Value::as_str) != Some("choice") {
        return Err(DecideError::InvalidResponse);
    }
    let choice = answer
        .get("choice")
        .and_then(Value::as_str)
        .ok_or(DecideError::InvalidResponse)?;
    if !criteria.contains_key(choice) {
        return Err(DecideError::InvalidResponse);
    }
    let probabilities = match answer.get("probabilities") {
        None | Some(Value::Null) => None,
        Some(Value::Object(map)) => {
            if map.len() != criteria.len()
                || map.keys().any(|key| !criteria.contains_key(key.as_str()))
            {
                return Err(DecideError::InvalidResponse);
            }
            let values: BTreeMap<String, f64> = map
                .iter()
                .map(|(key, value)| {
                    value
                        .as_f64()
                        .filter(|p| p.is_finite() && (0.0..=1.0).contains(p))
                        .map(|p| (key.clone(), p))
                        .ok_or(DecideError::InvalidResponse)
                })
                .collect::<Result<_, _>>()?;
            if (values.values().sum::<f64>() - 1.0).abs() > tolerance {
                return Err(DecideError::InvalidResponse);
            }
            Some(values)
        }
        _ => return Err(DecideError::InvalidResponse),
    };
    if require_probabilities && probabilities.is_none() {
        return Ok(Decision::Refusal {
            refused: true,
            reason: "the model answered without probabilities",
            backend: backend.to_owned(),
            model: resolved.to_owned(),
        });
    }
    Ok(Decision::Success {
        choice: choice.to_owned(),
        probabilities,
        backend: backend.to_owned(),
        model: resolved.to_owned(),
    })
}

fn one_line(text: &str) -> Option<String> {
    let mut chars = text.trim().chars().map(|c| {
        if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
            ' '
        } else {
            c
        }
    });
    let mut line: String = chars.by_ref().take(300).collect();
    if chars.next().is_some() {
        line.push('…');
    }
    (!line.trim().is_empty()).then_some(line)
}

fn status_error(response: &Response) -> DecideError {
    let status = response.status;
    // Never error.metadata: it can hold the text that was sent.
    let reason = match serde_json::from_slice::<Value>(&response.body) {
        Ok(body) => body
            .pointer("/error/message")
            .and_then(Value::as_str)
            .and_then(one_line),
        Err(_) => None,
    };
    let error = OpenRouterError { status, reason };
    let wait = response
        .headers
        .iter()
        .find(|header| header.name.eq_ignore_ascii_case("retry-after"))
        .and_then(|header| one_line(&String::from_utf8_lossy(&header.value)))
        .map(|value| {
            if value.bytes().all(|b| b.is_ascii_digit()) {
                format!("{value} seconds")
            } else {
                value
            }
        });
    match status {
        401 => DecideError::KeyRefused(error),
        429 => DecideError::Throttled(error, wait),
        402 | 503 if wait.is_some() => DecideError::Throttled(error, wait),
        402 => DecideError::InsufficientCredits(error),
        408 | 500..=599 => DecideError::Unavailable(error),
        _ => DecideError::Rejected(error),
    }
}

fn http_error(error: HttpError) -> DecideError {
    match error.code {
        HttpErrorCode::Denied => DecideError::Denied,
        HttpErrorCode::Timeout => DecideError::Timeout,
        HttpErrorCode::HostCallLimit
        | HttpErrorCode::RequestTooLarge
        | HttpErrorCode::ResponseTooLarge => DecideError::Budget,
        code => DecideError::Transport(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::mpsc;
    use std::time::Duration;

    fn input(backend: &str, model: &str) -> ChooseInput {
        ChooseInput {
            backend: backend.into(),
            model: model.into(),
            evidence: vec![Record {
                tool: Tool::Bash,
                outcome: Outcome::Failure,
                exit_status: Some(1),
                age_ms: 17,
                bytes: 512,
                pinned: false,
            }],
            labels: vec!["original".into(), "summary".into()],
            require_probabilities: true,
        }
    }

    fn error(code: HttpErrorCode) -> HttpError {
        HttpError {
            code,
            message: "synthetic host failure".into(),
        }
    }

    #[test]
    fn native_stalled_http_timeout_consumes_one_request_without_retry() {
        let calls = Cell::new(0);
        let (_sender, receiver) = mpsc::channel::<()>();
        let result = choose(input("openrouter-jev", JEV), OPENROUTER, &mut |_| {
            calls.set(calls.get() + 1);
            assert!(matches!(
                receiver.recv_timeout(Duration::from_millis(10)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ));
            Err(error(HttpErrorCode::Timeout))
        });
        let failure = result.err().expect("timeout");
        assert_eq!(failure, DecideError::Timeout);
        assert_eq!(failure.code().status().get(), 124);
        assert_eq!(failure.to_string(), "decision request timed out");
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn native_transport_failures_name_only_the_code() {
        for (code, message) in [
            (HttpErrorCode::Dns, "OpenRouter couldn't be reached (dns)"),
            (
                HttpErrorCode::Connect,
                "OpenRouter couldn't be reached (connect)",
            ),
            (HttpErrorCode::Tls, "OpenRouter couldn't be reached (tls)"),
            (
                HttpErrorCode::Protocol,
                "the connection to OpenRouter failed (protocol)",
            ),
            (
                HttpErrorCode::Internal,
                "the connection to OpenRouter failed (internal)",
            ),
        ] {
            let failure = choose(input("openrouter-jev", JEV), OPENROUTER, &mut |_| {
                Err(error(code))
            })
            .err()
            .expect("transport failure");
            assert_eq!(failure, DecideError::Transport(code));
            assert_eq!(failure.code().status().get(), 1);
            assert_eq!(failure.to_string(), message);
        }
    }

    #[test]
    fn native_service_errors_are_distinct_from_broker_denial() {
        let reply = |status| OpenRouterError {
            status,
            reason: None,
        };
        for (status, expected) in [
            (401, DecideError::KeyRefused(reply(401))),
            (402, DecideError::InsufficientCredits(reply(402))),
            (403, DecideError::Rejected(reply(403))),
            (429, DecideError::Throttled(reply(429), None)),
            (503, DecideError::Unavailable(reply(503))),
        ] {
            let failure = choose(input("openrouter-jev", JEV), OPENROUTER, &mut |_| {
                Ok(Response {
                    status,
                    headers: vec![],
                    body: vec![],
                })
            });
            assert_eq!(failure.err(), Some(expected));
        }
        assert_eq!(
            http_error(error(HttpErrorCode::Denied)),
            DecideError::Denied
        );
    }

    #[test]
    fn native_invocation_budget_charges_one_request_and_never_retries() {
        let calls = Cell::new(0);
        let budget = Cell::new(1_u32);
        let mut send = |_: Request| {
            calls.set(calls.get() + 1);
            if budget.get() == 0 {
                return Err(error(HttpErrorCode::HostCallLimit));
            }
            budget.set(budget.get() - 1);
            Ok(Response {
                status: 200,
                headers: vec![],
                body: serde_json::to_vec(&json!({
                    "model": JEV,
                    "answers": {"decision": {
                        "type": "choice", "choice": "summary",
                        "probabilities": {"original": 0.2, "summary": 0.8}
                    }}
                }))
                .expect("synthetic answer"),
            })
        };
        let first = choose(input("openrouter-jev", JEV), OPENROUTER, &mut send);
        assert!(matches!(first, Ok(Decision::Success { ref choice, .. }) if choice == "summary"));
        assert_eq!(budget.get(), 0);
        let next = choose(input("openrouter-jev", JEV), OPENROUTER, &mut send);
        assert!(matches!(next, Err(DecideError::Budget)));
        assert_eq!(calls.get(), 2);
    }
}
