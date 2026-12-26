use clap::{Parser, Subcommand, ValueEnum};
use dekopon_provider_sdk::provider::endpoint::Base;
use dekopon_provider_sdk::provider::{
    Capability, Code, Failure, Http, Proposal, Provider, Settings, Stdout, Usage,
};
use dekopon_provider_sdk::provider::{Header, HttpError, HttpErrorCode, Request, Response};
use dekopon_provider_sdk::{EffectKind, RiskLevel};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fmt;
use std::io::Write;

const OPENROUTER: Base = Base::from_static("https://openrouter.ai");
const LUNA: &str = "openai/gpt-6-luna-decisions";
const JEV: &str = "typesafe/jev-1.13";
const MAX_RECORDS: usize = 256;
const MAX_LABELS: usize = 32;
const MAX_LABEL_BYTES: usize = 128;
const MAX_TEXT_BYTES: usize = 16 * 1024;
const TOLERANCE: f64 = 0.01;
const CHOOSE_EXAMPLE: &str = r#"Example:
  decide choose '{"backend":"openrouter-jev","model":"typesafe/jev-1.13","evidence":[{"tool":"bash","outcome":"failure","ageMs":17,"bytes":512,"pinned":false}],"labels":["retry","stop"],"requireProbabilities":false}'

One request sends recorded tool facts and labels to OpenRouter. No free text is accepted.
The choice is advice, never a permission."#;
const ASK_EXAMPLE: &str = r#"Example:
  decide ask --question "What does this message need?" \
    --answer reply --answer escalate --answer ignore --text "$message"

It prints one JSON line; branch on its "choice":
  {"choice":"reply","backend":"openrouter-jev","model":"typesafe/jev-1.13-20260917"}
"probabilities" appears when the model returns them. The choice is advice, never a permission."#;

#[derive(Parser)]
#[command(name = "decide", version, subcommand_required = true, after_help = ASK_EXAMPLE)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Choose a label for recorded tool facts, from one JSON request
    #[command(after_help = CHOOSE_EXAMPLE)]
    Choose { request: String },
    /// Answer your own multiple-choice question about a short text
    #[command(after_help = ASK_EXAMPLE)]
    Ask(AskArgs),
}

#[derive(clap::Args)]
struct AskArgs {
    /// The question to answer, up to 16 KiB
    #[arg(long, allow_hyphen_values = true)]
    question: String,
    /// A possible answer; give 2 to 32, each up to 128 letters, digits, '-', '_' or '.'
    #[arg(long = "answer", required = true, allow_hyphen_values = true)]
    answers: Vec<String>,
    /// The text to judge, up to 16 KiB. It goes to OpenRouter with the question, and OpenRouter is
    /// asked to use only a vendor that promises not to keep them
    #[arg(long, allow_hyphen_values = true)]
    text: String,
    /// The decision model to ask. Use jev for private text: luna's vendor may keep any text, flagged
    /// or not, to look for abuse
    #[arg(long, value_enum, default_value_t = Model::Jev)]
    model: Model,
}

#[derive(Clone, Copy, ValueEnum)]
enum Model {
    Jev,
    Luna,
}

impl Model {
    fn profile(self) -> (&'static str, &'static str) {
        match self {
            Self::Jev => ("openrouter-jev", JEV),
            Self::Luna => ("openrouter-luna", LUNA),
        }
    }
}

pub struct Decide;

impl Provider for Decide {
    const ID: &'static str = "decide";
    const COMMAND_WORDS: &'static [&'static str] = &["decide"];
    const DESCRIPTION: &'static str = "Choose an advisory label via native OpenRouter Decisions";
    type Args = Args;
    type Capabilities = (Choose, Ask);

    fn propose(args: Args, _stdin_piped: bool) -> Result<Proposal<Self>, Usage> {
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
                let (backend, model) = model.profile();
                Ok(Proposal::to::<Ask>(AskInput {
                    backend: backend.to_owned(),
                    model: model.to_owned(),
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
    text: String,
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
    InvalidFields(InputErrors),
    UnsupportedProfile,
    InvalidResponse,
    Transport,
    Denied,
    Timeout,
    Throttled,
    Budget,
    NoZeroRetentionVendor,
    Unavailable,
}

impl fmt::Display for DecideError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidInput => "invalid decision input",
            Self::InvalidFields(errors) => return errors.fmt(f),
            Self::UnsupportedProfile => "unsupported decision profile",
            Self::InvalidResponse => "invalid decision response",
            Self::Transport => "decision transport failed",
            Self::Denied => "decision egress denied",
            Self::Timeout => "decision request timed out",
            Self::Throttled => "decision request throttled",
            Self::Budget => "decision invocation budget exhausted",
            Self::NoZeroRetentionVendor => {
                "OpenRouter answered 404: it offered no vendor that promises not to keep the text; if this repeats, ask the operator to check the model and baseUrl"
            }
            Self::Unavailable => "decision endpoint returned an error status",
        })
    }
}

impl Failure for DecideError {
    fn code(&self) -> Code {
        match self {
            Self::InvalidInput | Self::InvalidFields(_) => Code::INVALID_INPUT,
            Self::UnsupportedProfile => Code::new("unsupported-profile"),
            Self::InvalidResponse => Code::new("invalid-response"),
            Self::Transport => Code::new("http-failed"),
            Self::Denied => Code::new("egress-denied"),
            Self::Timeout => Code::new("timeout"),
            Self::Throttled => Code::new("throttled"),
            Self::Budget => Code::new("budget-exhausted"),
            Self::NoZeroRetentionVendor => Code::new("no-zero-retention-vendor"),
            Self::Unavailable => Code::new("unavailable"),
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
    LongQuestion,
    BlankText,
    LongText,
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
                InputIssue::LongQuestion => write!(
                    f,
                    "--question must be at most {} KiB",
                    MAX_TEXT_BYTES / 1024
                ),
                InputIssue::BlankText => f.write_str("--text must not be blank"),
                InputIssue::LongText => {
                    write!(f, "--text must be at most {} KiB", MAX_TEXT_BYTES / 1024)
                }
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
    fn check_labels(mut self, field: LabelField, labels: &[String]) -> Result<(), DecideError> {
        if !(2..=MAX_LABELS).contains(&labels.len()) {
            self.issues.push(InputIssue::Count(field));
        }
        let mut seen = BTreeSet::new();
        if labels.iter().any(|label| !seen.insert(label)) {
            self.issues.push(InputIssue::Duplicate(field));
        }
        if labels.iter().any(|label| {
            label.is_empty()
                || label.len() > MAX_LABEL_BYTES
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        }) {
            self.issues.push(InputIssue::InvalidLabel(field));
        }
        if self.issues.is_empty() {
            Ok(())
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
    const DESCRIPTION: &'static str = "Send a question and a short text to OpenRouter and choose one offered answer; advisory only";
    const EFFECT: EffectKind = EffectKind::ReadOnly;
    const RISK: RiskLevel = RiskLevel::Low;
    type Input = AskInput;
    type Needs = (Settings<DecideSettings>, Http);
    type Error = DecideError;

    fn run(
        input: Self::Input,
        (settings, http): Self::Needs,
        out: &mut Stdout,
    ) -> Result<(), Self::Error> {
        let result = ask(input, settings.into_inner().base_url, &mut |request| {
            http.send(request)
        })?;
        print(&result, out)
    }
}

fn print(decision: &Decision, out: &mut Stdout) -> Result<(), DecideError> {
    serde_json::to_writer(&mut *out, decision).map_err(|_| DecideError::InvalidResponse)?;
    out.write_all(b"\n")
        .map_err(|_| DecideError::InvalidResponse)
}

struct Question {
    backend: String,
    model: String,
    instructions: String,
    labels: Vec<String>,
    state: Value,
    require_probabilities: bool,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Decision {
    Success {
        choice: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        probabilities: Option<std::collections::BTreeMap<String, f64>>,
        backend: String,
        model: String,
    },
    Refusal {
        refused: bool,
        backend: String,
        model: String,
    },
}

fn refusal(input: &Question) -> Decision {
    Decision::Refusal {
        refused: true,
        backend: input.backend.clone(),
        model: input.model.clone(),
    }
}

fn choose(
    input: ChooseInput,
    base: Base,
    send: &mut dyn FnMut(Request) -> Result<Response, HttpError>,
) -> Result<Decision, DecideError> {
    let mut errors = InputErrors::default();
    if input.evidence.is_empty() || input.evidence.len() > MAX_RECORDS {
        errors.issues.push(InputIssue::EvidenceCount);
    }
    errors.check_labels(LabelField::Labels, &input.labels)?;
    decide(
        Question {
            backend: input.backend,
            model: input.model,
            instructions: "Choose the best matching label for the supplied evidence.".to_owned(),
            labels: input.labels,
            state: json!({"records": input.evidence}),
            require_probabilities: input.require_probabilities,
        },
        base,
        send,
    )
}

fn ask(
    input: AskInput,
    base: Base,
    send: &mut dyn FnMut(Request) -> Result<Response, HttpError>,
) -> Result<Decision, DecideError> {
    let mut errors = InputErrors::default();
    for (words, blank, long) in [
        (
            &input.question,
            InputIssue::BlankQuestion,
            InputIssue::LongQuestion,
        ),
        (&input.text, InputIssue::BlankText, InputIssue::LongText),
    ] {
        if words.trim().is_empty() {
            errors.issues.push(blank);
        }
        if words.len() > MAX_TEXT_BYTES {
            errors.issues.push(long);
        }
    }
    errors.check_labels(LabelField::Answers, &input.answers)?;
    decide(
        Question {
            backend: input.backend,
            model: input.model,
            instructions: input.question,
            labels: input.answers,
            state: Value::String(input.text),
            require_probabilities: false,
        },
        base,
        send,
    )
}

fn decide(
    input: Question,
    base: Base,
    send: &mut dyn FnMut(Request) -> Result<Response, HttpError>,
) -> Result<Decision, DecideError> {
    let capable = match (input.backend.as_str(), input.model.as_str()) {
        ("openrouter-luna", LUNA) => false,
        ("openrouter-jev", JEV) => true,
        _ => return Err(DecideError::UnsupportedProfile),
    };
    if input.require_probabilities && !capable {
        return Ok(refusal(&input));
    }
    let criteria: std::collections::BTreeMap<_, _> = input
        .labels
        .iter()
        .map(|label| (label.clone(), label.clone()))
        .collect();
    let body = serde_json::to_vec(&json!({
        "model": input.model,
        "provider": {"zdr": true, "data_collection": "deny"},
        "questions": {"decision": {"type": "choice", "instructions": input.instructions, "criteria": criteria}},
        "state": input.state,
    })).map_err(|_| DecideError::InvalidInput)?;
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
        401 | 403 => return Err(DecideError::Denied),
        404 => return Err(DecideError::NoZeroRetentionVendor),
        429 => return Err(DecideError::Throttled),
        _ => return Err(DecideError::Unavailable),
    }
    let wire: Value =
        serde_json::from_slice(&response.body).map_err(|_| DecideError::InvalidResponse)?;
    let resolved = wire
        .get("model")
        .and_then(Value::as_str)
        .ok_or(DecideError::InvalidResponse)?;
    if resolved.len() > 128
        || (resolved != input.model && !resolved.starts_with(&format!("{}-", input.model)))
    {
        return Err(DecideError::InvalidResponse);
    }
    let answer = wire
        .pointer("/answers/decision")
        .ok_or(DecideError::InvalidResponse)?;
    if answer.get("type").and_then(Value::as_str) != Some("choice") {
        return Err(DecideError::InvalidResponse);
    }
    let choice = answer
        .get("choice")
        .and_then(Value::as_str)
        .ok_or(DecideError::InvalidResponse)?;
    if !input.labels.iter().any(|label| label == choice) {
        return Err(DecideError::InvalidResponse);
    }
    let probabilities = match answer.get("probabilities") {
        None | Some(Value::Null) => None,
        Some(Value::Object(map)) => {
            if map.len() != input.labels.len() || map.keys().any(|key| !input.labels.contains(key))
            {
                return Err(DecideError::InvalidResponse);
            }
            let values: std::collections::BTreeMap<String, f64> = map
                .iter()
                .map(|(key, value)| {
                    value
                        .as_f64()
                        .filter(|p| p.is_finite() && (0.0..=1.0).contains(p))
                        .map(|p| (key.clone(), p))
                        .ok_or(DecideError::InvalidResponse)
                })
                .collect::<Result<_, _>>()?;
            if (values.values().sum::<f64>() - 1.0).abs() > TOLERANCE {
                return Err(DecideError::InvalidResponse);
            }
            Some(values)
        }
        _ => return Err(DecideError::InvalidResponse),
    };
    if input.require_probabilities && probabilities.is_none() {
        return Ok(Decision::Refusal {
            refused: true,
            backend: input.backend,
            model: resolved.to_owned(),
        });
    }
    Ok(Decision::Success {
        choice: choice.to_owned(),
        probabilities,
        backend: input.backend,
        model: resolved.to_owned(),
    })
}

fn http_error(error: HttpError) -> DecideError {
    match error.code {
        HttpErrorCode::Denied => DecideError::Denied,
        HttpErrorCode::Timeout => DecideError::Timeout,
        HttpErrorCode::HostCallLimit
        | HttpErrorCode::RequestTooLarge
        | HttpErrorCode::ResponseTooLarge => DecideError::Budget,
        _ => DecideError::Transport,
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
        assert!(matches!(result, Err(DecideError::Timeout)));
        assert_eq!(calls.get(), 1);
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
