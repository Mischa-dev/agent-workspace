//! Built-in artifact templates: a design made from a few inputs, with no
//! code to write. Each is a small static bundle like any other (an entry
//! page, the shared style and a script) and a manifest that declares what
//! it reads and collects; a design made from one remembers the template,
//! its version and the inputs, so it can be made again with other inputs.
//! Any template's inputs may carry a `brand` (`brand.rs`): a name, a logo,
//! colours, corners and type, written to a stylesheet of its own.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    BundleFile, TemplateUse, brand,
    manifest::{Binding, BindingSource, Manifest, Poll, PollResults, Problem, ResponseChannel},
};

const BASE_CSS: &str = include_str!("templates/base.css");
const COMMON_JS: &str = include_str!("templates/common.js");

/// A template as it is listed.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactTemplateInfo")]
pub struct TemplateInfo {
    pub key: &'static str,
    pub version: i32,
    pub title: &'static str,
    pub description: &'static str,
    /// How to fill it well, in a few lines.
    pub guidance: &'static str,
    /// The JSON Schema of its inputs, `brand` among them.
    pub inputs: serde_json::Value,
    /// Inputs that make a working design, to start from. An id in it
    /// stands for one of yours.
    pub example: serde_json::Value,
}

struct Template {
    key: &'static str,
    version: i32,
    title: &'static str,
    description: &'static str,
    guidance: &'static str,
    example: fn() -> serde_json::Value,
    script: &'static str,
    schema: fn() -> serde_json::Value,
    /// Reads the inputs: the manifest they make, or what is wrong.
    manifest: fn(&serde_json::Value) -> Result<Manifest, Vec<Problem>>,
}

fn schema_of<T: JsonSchema>() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(T)).unwrap_or(serde_json::Value::Null)
}

const TEMPLATES: &[Template] = &[
    Template {
        key: "poll",
        version: 1,
        title: "Poll",
        description: "One question with a few choices. Each person votes once; the tally \
                      shows to everyone, to those who voted, or only to those who read \
                      responses.",
        guidance: "Ask one thing, with a few choices that don't overlap, each a few words. Use \
                   results: managers when the tally shouldn't sway or expose anyone. A \
                   scratch artifact takes no votes: make it with retention kept.",
        example: poll_example,
        script: include_str!("templates/poll.js"),
        schema: schema_of::<PollInputs>,
        manifest: poll,
    },
    Template {
        key: "form",
        version: 1,
        title: "Form",
        description: "A short form. Each submission is kept as a response that those who \
                      read responses can list, and that an automation can act on.",
        guidance: "Ask only for what will be used, and mark few fields required. A field's id is \
                   the key of its value in every response, so name it for whoever reads the \
                   data. A scratch artifact takes no responses: make it with retention kept.",
        example: form_example,
        script: include_str!("templates/form.js"),
        schema: schema_of::<FormInputs>,
        manifest: form,
    },
    Template {
        key: "what_if",
        version: 1,
        title: "What-if",
        description: "Sliders over a column of numbers from a sheet: nudge each line and \
                      watch the total. The sheet is only read, with each viewer's own access.",
        guidance: "Point it at a block of two columns: labels, then numbers. A named range \
                   keeps working when rows are added. Each viewer sees the numbers only if \
                   they can read the sheet, so put it where the sheet's readers are.",
        example: what_if_example,
        script: include_str!("templates/what_if.js"),
        schema: schema_of::<WhatIfInputs>,
        manifest: what_if,
    },
    Template {
        key: "compare",
        version: 1,
        title: "Compare options",
        description: "Alternatives side by side, each with a title, a description and an \
                      optional picture, with one pick for each person and room for a note.",
        guidance: "Give 2 to 8 options, each with a title that stands alone and a line saying \
                   what differs. Send pictures in files and name each in its option's image, \
                   with imageAlt for someone who can't see it.",
        example: compare_example,
        script: include_str!("templates/compare.js"),
        schema: schema_of::<CompareInputs>,
        manifest: compare,
    },
    Template {
        key: "blank",
        version: 1,
        title: "Blank",
        description: "A starting page wired to the host interface, to change into anything.",
        guidance: "A starting page for a design of your own. Keep the host script in the page, \
                   and when you replace the files, declare what the design reads and collects \
                   in manifest.",
        example: blank_example,
        script: include_str!("templates/blank.js"),
        schema: schema_of::<BlankInputs>,
        manifest: blank,
    },
];

/// Every template, in the order a picker shows them.
pub fn list() -> Vec<TemplateInfo> {
    TEMPLATES
        .iter()
        .map(|template| TemplateInfo {
            key: template.key,
            version: template.version,
            title: template.title,
            description: template.description,
            guidance: template.guidance,
            inputs: with_brand((template.schema)()),
            example: (template.example)(),
        })
        .collect()
}

/// A template's schema with the `brand` every template takes.
fn with_brand(mut schema: serde_json::Value) -> serde_json::Value {
    let mut brand = brand::schema();
    if let Some(object) = brand.as_object_mut() {
        object.remove("$schema");
        object.remove("title");
    }
    if let Some(properties) = schema
        .get_mut("properties")
        .and_then(serde_json::Value::as_object_mut)
    {
        properties.insert("brand".to_owned(), brand);
    }
    schema
}

fn poll_example() -> serde_json::Value {
    serde_json::json!({
        "question": "Which day works for the review?",
        "choices": [{"id": "tue", "label": "Tuesday"}, {"id": "thu", "label": "Thursday"}],
        "results": "voters",
    })
}

fn form_example() -> serde_json::Value {
    serde_json::json!({
        "heading": "Request a laptop",
        "intro": "Orders go out on Fridays.",
        "fields": [
            {"id": "name", "label": "Your name", "required": true},
            {"id": "model", "label": "Model", "type": "choice",
             "options": ["13 inch", "15 inch"], "required": true},
            {"id": "notes", "label": "Anything else", "type": "long_text"},
        ],
        "submitLabel": "Send request",
        "thanks": "Thanks. You'll hear back by Friday.",
    })
}

fn what_if_example() -> serde_json::Value {
    serde_json::json!({
        "heading": "What if costs change?",
        "sheetId": Uuid::nil(),
        "namedRange": "Costs",
        "unit": "$",
    })
}

fn compare_example() -> serde_json::Value {
    serde_json::json!({
        "heading": "Which landing page?",
        "options": [
            {"id": "bold", "title": "Bold", "description": "A large headline and one button."},
            {"id": "quiet", "title": "Quiet", "description": "Smaller type and more detail."},
        ],
        "brand": {"pack": "generic", "name": "Your name here", "accent": "#b4532a"},
    })
}

fn blank_example() -> serde_json::Value {
    serde_json::json!({"heading": "Hello", "body": "Replace this page with your own files."})
}

/// A design made from a template.
pub(crate) struct Rendered {
    pub(crate) manifest: Manifest,
    pub(crate) files: Vec<BundleFile>,
    pub(crate) template: TemplateUse,
}

/// Fills template `key` with `inputs`. `extra` are files sent along (the
/// pictures a comparison shows): they join the bundle, and none may take
/// the place of a file the template makes.
pub(crate) fn render(
    key: &str,
    inputs: serde_json::Value,
    title: &str,
    extra: Vec<BundleFile>,
) -> Result<Rendered, Vec<Problem>> {
    let Some(template) = TEMPLATES.iter().find(|template| template.key == key) else {
        return Err(vec![Problem {
            at: "template.key".into(),
            message: format!(
                "There is no template “{key}”. The templates are: {}.",
                TEMPLATES
                    .iter()
                    .map(|template| template.key)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }]);
    };
    // The brand is read out of the inputs first: the template takes the
    // rest, and the design remembers both.
    let mut asked = inputs.clone();
    let brand = brand::take(&mut asked, &extra);
    let manifest = (template.manifest)(&asked);
    let (brand, manifest) = match (brand, manifest) {
        (Ok(brand), Ok(manifest)) => (brand, manifest),
        (brand, manifest) => {
            let mut problems = brand.err().unwrap_or_default();
            problems.extend(manifest.err().unwrap_or_default());
            return Err(problems);
        }
    };
    let mut files = vec![
        BundleFile::text("index.html", page(title, &asked, &brand)),
        BundleFile::text("base.css", BASE_CSS),
        BundleFile::text("app.js", format!("{COMMON_JS}\n{}", template.script)),
    ];
    if !brand.is_plain() {
        files.push(BundleFile::text(brand::STYLE_PATH, brand.style()));
    }
    let mut problems = Vec::new();
    for file in extra {
        if files
            .iter()
            .any(|made| made.path.eq_ignore_ascii_case(&file.path))
        {
            problems.push(Problem {
                at: file.path.clone(),
                message: "The template makes a file with this path. Give yours another name."
                    .into(),
            });
        }
        files.push(file);
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(Rendered {
        manifest,
        files,
        template: TemplateUse {
            key: template.key.to_owned(),
            version: template.version,
            inputs,
        },
    })
}

/// Text for an HTML element's content.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The entry page every template shares: the inputs as data (never as
/// markup), the host interface, then the template's script.
fn page(title: &str, inputs: &serde_json::Value, brand: &brand::Checked) -> String {
    // Inside a script element only `<` could end it early.
    let data = inputs.to_string().replace('<', "\\u003c");
    let style = if brand.is_plain() {
        String::new()
    } else {
        format!("<link rel=\"stylesheet\" href=\"{}\">\n", brand::STYLE_PATH)
    };
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{}</title>\n<link rel=\"stylesheet\" href=\"base.css\">\n{style}</head>\n<body>\n\
         {}<main id=\"app\"></main>\n\
         <script type=\"application/json\" id=\"inputs\">{data}</script>\n\
         <script src=\"_aw/host.js\"></script>\n<script src=\"app.js\"></script>\n\
         </body>\n</html>\n",
        escaped(title),
        brand.header(),
    )
}

fn read<T: serde::de::DeserializeOwned>(inputs: &serde_json::Value) -> Result<T, Vec<Problem>> {
    serde_json::from_value(inputs.clone()).map_err(|error| {
        vec![Problem {
            at: "template.inputs".into(),
            message: format!("{error}. See artifact_template_list for this template's inputs."),
        }]
    })
}

fn problem(at: &str, message: impl Into<String>) -> Problem {
    Problem {
        at: format!("template.inputs.{at}"),
        message: message.into(),
    }
}

fn check_text(problems: &mut Vec<Problem>, at: &str, text: &str, most: usize) {
    if text.trim().is_empty() || text.chars().count() > most {
        problems.push(problem(at, format!("Give 1 to {most} characters.")));
    }
}

/// Text as one line of at most `most` characters, as a manifest's titles and
/// labels are kept.
fn one_line(text: &str, most: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(most)
        .collect()
}

/// A heading as a poll's or a channel's title.
fn headline(text: &str) -> String {
    one_line(text, 120)
}

/// What a choice or a field is called, for whoever reads what was collected.
fn label_of(text: &str) -> String {
    one_line(text, super::manifest::MAX_LABEL)
}

/// Whether `id` can name a choice or a field: what the manifest allows for
/// a poll's choices.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn finish(manifest: Manifest, problems: Vec<Problem>) -> Result<Manifest, Vec<Problem>> {
    if problems.is_empty() {
        Ok(manifest)
    } else {
        Err(problems)
    }
}

// ---------------------------------------------------------------------------
// poll

/// Who sees a poll's tally.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "ArtifactTallyFor")]
pub enum TallyFor {
    Everyone,
    /// Only after voting.
    #[default]
    Voters,
    /// Only those who read responses.
    Managers,
}

impl From<TallyFor> for PollResults {
    fn from(value: TallyFor) -> Self {
        match value {
            TallyFor::Everyone => Self::Everyone,
            TallyFor::Voters => Self::Voters,
            TallyFor::Managers => Self::Managers,
        }
    }
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactPollChoice")]
pub struct Choice {
    /// A short name votes are counted under: letters, digits, `.`, `_`, `-`.
    pub id: String,
    /// What people read.
    pub label: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactPollInputs")]
pub struct PollInputs {
    pub question: String,
    /// A line under the question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// 2 to 10 choices.
    pub choices: Vec<Choice>,
    /// Whether a vote can be changed afterwards.
    #[serde(default)]
    pub changeable: bool,
    /// Who sees the tally. Left out, those who voted.
    #[serde(default)]
    pub results: TallyFor,
}

fn check_choices(problems: &mut Vec<Problem>, at: &str, ids: &[&str], most: usize) {
    if !(2..=most).contains(&ids.len()) {
        problems.push(problem(at, format!("Give 2 to {most}.")));
    }
    for (index, id) in ids.iter().enumerate() {
        if !valid_id(id) {
            problems.push(problem(
                &format!("{at}[{index}].id"),
                "Use up to 40 letters, digits, '.', '_' or '-'.",
            ));
        }
        if ids[..index].contains(id) {
            problems.push(problem(&format!("{at}[{index}].id"), "Two share this id."));
        }
    }
}

fn poll(inputs: &serde_json::Value) -> Result<Manifest, Vec<Problem>> {
    let inputs: PollInputs = read(inputs)?;
    let mut problems = Vec::new();
    check_text(&mut problems, "question", &inputs.question, 300);
    if let Some(detail) = &inputs.detail {
        check_text(&mut problems, "detail", detail, 500);
    }
    let ids = inputs
        .choices
        .iter()
        .map(|choice| choice.id.as_str())
        .collect::<Vec<_>>();
    check_choices(&mut problems, "choices", &ids, 10);
    for (index, choice) in inputs.choices.iter().enumerate() {
        check_text(
            &mut problems,
            &format!("choices[{index}].label"),
            &choice.label,
            200,
        );
    }
    finish(
        Manifest {
            polls: vec![Poll {
                id: "choice".into(),
                title: Some(headline(&inputs.question)),
                choices: ids.iter().map(|id| (*id).to_owned()).collect(),
                labels: inputs
                    .choices
                    .iter()
                    .map(|choice| (choice.id.clone(), label_of(&choice.label)))
                    .collect(),
                changeable: inputs.changeable,
                results: inputs.results.into(),
            }],
            ..Manifest::default()
        },
        problems,
    )
}

// ---------------------------------------------------------------------------
// form

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "ArtifactFormFieldType")]
pub enum FormFieldType {
    #[default]
    Text,
    LongText,
    Number,
    /// One of `options`.
    Choice,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactFormField")]
pub struct Field {
    /// The name its value is kept under: letters, digits, `.`, `_`, `-`.
    pub id: String,
    pub label: String,
    #[serde(default, rename = "type")]
    pub kind: FormFieldType,
    /// For a choice: what can be picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<String>>,
    #[serde(default)]
    pub required: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactFormInputs")]
pub struct FormInputs {
    pub heading: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intro: Option<String>,
    /// 1 to 20 fields.
    pub fields: Vec<Field>,
    /// The button's words. Left out, "Send".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submit_label: Option<String>,
    /// What shows after sending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thanks: Option<String>,
}

fn form(inputs: &serde_json::Value) -> Result<Manifest, Vec<Problem>> {
    let inputs: FormInputs = read(inputs)?;
    let mut problems = Vec::new();
    check_text(&mut problems, "heading", &inputs.heading, 200);
    for (at, text, most) in [
        ("intro", &inputs.intro, 1000),
        ("submitLabel", &inputs.submit_label, 40),
        ("thanks", &inputs.thanks, 300),
    ] {
        if let Some(text) = text {
            check_text(&mut problems, at, text, most);
        }
    }
    if !(1..=20).contains(&inputs.fields.len()) {
        problems.push(problem("fields", "Give 1 to 20 fields."));
    }
    for (index, field) in inputs.fields.iter().enumerate() {
        let at = format!("fields[{index}]");
        if !valid_id(&field.id) {
            problems.push(problem(
                &format!("{at}.id"),
                "Use up to 40 letters, digits, '.', '_' or '-'.",
            ));
        }
        if inputs.fields[..index]
            .iter()
            .any(|other| other.id == field.id)
        {
            problems.push(problem(&format!("{at}.id"), "Two fields share this id."));
        }
        check_text(&mut problems, &format!("{at}.label"), &field.label, 200);
        let options = field.options.as_deref().unwrap_or_default();
        if field.kind == FormFieldType::Choice {
            if !(2..=30).contains(&options.len()) {
                problems.push(problem(
                    &format!("{at}.options"),
                    "A choice has 2 to 30 options.",
                ));
            }
            for (number, option) in options.iter().enumerate() {
                check_text(
                    &mut problems,
                    &format!("{at}.options[{number}]"),
                    option,
                    100,
                );
            }
        } else if field.options.is_some() {
            problems.push(problem(
                &format!("{at}.options"),
                "Only a field of type choice has options.",
            ));
        }
    }
    finish(
        Manifest {
            responses: vec![ResponseChannel {
                channel: "responses".into(),
                title: Some(headline(&inputs.heading)),
                labels: inputs
                    .fields
                    .iter()
                    .take(super::manifest::MAX_FIELD_LABELS)
                    .map(|field| (field.id.clone(), label_of(&field.label)))
                    .collect(),
            }],
            ..Manifest::default()
        },
        problems,
    )
}

// ---------------------------------------------------------------------------
// what_if

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactWhatIfInputs")]
pub struct WhatIfInputs {
    pub heading: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intro: Option<String>,
    /// The sheet the numbers come from: its id.
    #[schemars(with = "String")]
    pub sheet_id: Uuid,
    /// A range such as A2:B12, or Budget!A2:B12 for a tab by name. Give
    /// this or `namedRange`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
    /// A named range of the sheet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named_range: Option<String>,
    /// Which column of the range holds each line's label, from 1. Left
    /// out, the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_column: Option<u8>,
    /// Which column holds each line's number, from 1. Left out, the
    /// second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_column: Option<u8>,
    /// Shown before each number, such as a currency sign.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

fn what_if(inputs: &serde_json::Value) -> Result<Manifest, Vec<Problem>> {
    let inputs: WhatIfInputs = read(inputs)?;
    let mut problems = Vec::new();
    check_text(&mut problems, "heading", &inputs.heading, 200);
    if let Some(intro) = &inputs.intro {
        check_text(&mut problems, "intro", intro, 1000);
    }
    if let Some(unit) = &inputs.unit {
        check_text(&mut problems, "unit", unit, 8);
    }
    for (at, column) in [
        ("labelColumn", inputs.label_column),
        ("valueColumn", inputs.value_column),
    ] {
        if column.is_some_and(|column| !(1..=50).contains(&column)) {
            problems.push(problem(
                at,
                "A column is 1 to 50, counted inside the range.",
            ));
        }
    }
    let source = match (inputs.range, inputs.named_range) {
        (Some(range), None) => Some(BindingSource::SheetRange {
            sheet_id: inputs.sheet_id,
            tab: None,
            range,
        }),
        (None, Some(name)) => Some(BindingSource::SheetNamedRange {
            sheet_id: inputs.sheet_id,
            name,
        }),
        _ => {
            problems.push(problem("range", "Give either range or namedRange."));
            None
        }
    };
    finish(
        Manifest {
            bindings: source
                .map(|source| Binding {
                    name: "numbers".into(),
                    source,
                })
                .into_iter()
                .collect(),
            state: true,
            ..Manifest::default()
        },
        problems,
    )
}

// ---------------------------------------------------------------------------
// compare

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactCompareOption")]
pub struct CompareOption {
    /// A short name picks are counted under: letters, digits, `.`, `_`, `-`.
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// A picture's path among the files sent with the template, such as
    /// option-a.png.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// What the picture shows, for someone who can't see it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_alt: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactCompareInputs")]
pub struct CompareInputs {
    pub heading: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intro: Option<String>,
    /// 2 to 8 options.
    pub options: Vec<CompareOption>,
    /// Whether each person may pick one. Left out, yes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vote: Option<bool>,
    /// Whether people may send a note. Left out, yes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<bool>,
}

fn compare(inputs: &serde_json::Value) -> Result<Manifest, Vec<Problem>> {
    let inputs: CompareInputs = read(inputs)?;
    let mut problems = Vec::new();
    check_text(&mut problems, "heading", &inputs.heading, 200);
    if let Some(intro) = &inputs.intro {
        check_text(&mut problems, "intro", intro, 1000);
    }
    let ids = inputs
        .options
        .iter()
        .map(|option| option.id.as_str())
        .collect::<Vec<_>>();
    check_choices(&mut problems, "options", &ids, 8);
    for (index, option) in inputs.options.iter().enumerate() {
        let at = format!("options[{index}]");
        check_text(&mut problems, &format!("{at}.title"), &option.title, 200);
        if let Some(description) = &option.description {
            check_text(
                &mut problems,
                &format!("{at}.description"),
                description,
                2000,
            );
        }
        if let Some(alt) = &option.image_alt {
            check_text(&mut problems, &format!("{at}.imageAlt"), alt, 300);
        }
        if option
            .image
            .as_deref()
            .is_some_and(|image| !super::manifest::valid_path(image))
        {
            problems.push(problem(
                &format!("{at}.image"),
                "Name a file sent with the template by its path, such as option-a.png.",
            ));
        }
    }
    finish(
        Manifest {
            polls: (inputs.vote != Some(false))
                .then(|| Poll {
                    id: "pick".into(),
                    title: Some(headline(&inputs.heading)),
                    choices: ids.iter().map(|id| (*id).to_owned()).collect(),
                    labels: inputs
                        .options
                        .iter()
                        .map(|option| (option.id.clone(), label_of(&option.title)))
                        .collect(),
                    changeable: true,
                    results: PollResults::Voters,
                })
                .into_iter()
                .collect(),
            responses: (inputs.notes != Some(false))
                .then(|| ResponseChannel {
                    channel: "notes".into(),
                    title: Some("Notes".into()),
                    labels: [("note".to_owned(), "Note".to_owned())].into(),
                })
                .into_iter()
                .collect(),
            ..Manifest::default()
        },
        problems,
    )
}

// ---------------------------------------------------------------------------
// blank

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactBlankInputs")]
pub struct BlankInputs {
    pub heading: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

fn blank(inputs: &serde_json::Value) -> Result<Manifest, Vec<Problem>> {
    let inputs: BlankInputs = read(inputs)?;
    let mut problems = Vec::new();
    check_text(&mut problems, "heading", &inputs.heading, 200);
    if let Some(body) = &inputs.body {
        check_text(&mut problems, "body", body, 2000);
    }
    finish(Manifest::default(), problems)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::artifacts::manifest::{self, FileFacts};

    fn facts(files: &[BundleFile]) -> Vec<FileFacts<'_>> {
        files
            .iter()
            .map(|file| FileFacts {
                path: &file.path,
                byte_size: file.bytes.len(),
            })
            .collect()
    }

    #[test]
    fn every_template_makes_a_bundle_that_passes_the_checks() {
        let sheet = Uuid::nil();
        let examples = [
            (
                "poll",
                json!({ "question": "Lunch?", "choices": [
                    { "id": "a", "label": "Soup" }, { "id": "b", "label": "Salad" }] }),
            ),
            (
                "form",
                json!({ "heading": "Feedback", "fields": [
                    { "id": "name", "label": "Name", "required": true },
                    { "id": "mood", "label": "Mood", "type": "choice", "options": ["Good", "Bad"] }] }),
            ),
            (
                "what_if",
                json!({ "heading": "Budget", "sheetId": sheet, "range": "A2:B9" }),
            ),
            (
                "compare",
                json!({ "heading": "Pick a layout", "options": [
                    { "id": "a", "title": "Wide" }, { "id": "b", "title": "Narrow" }] }),
            ),
            ("blank", json!({ "heading": "Hello" })),
        ];
        assert_eq!(examples.len(), TEMPLATES.len());
        for (key, inputs) in examples {
            let rendered = render(key, inputs, "A title", Vec::new()).expect(key);
            assert_eq!(
                manifest::check(&rendered.manifest, &facts(&rendered.files)),
                vec![],
                "{key}"
            );
            assert_eq!(rendered.template.key, key);
        }
    }

    #[test]
    fn every_example_works_as_sent() {
        for info in list() {
            let rendered = render(info.key, info.example.clone(), "A title", Vec::new())
                .unwrap_or_else(|problems| panic!("{}: {problems:?}", info.key));
            assert_eq!(
                manifest::check(&rendered.manifest, &facts(&rendered.files)),
                vec![],
                "{}",
                info.key
            );
            assert!(!info.guidance.is_empty(), "{}", info.key);
            // The schema an agent reads names the brand it can send.
            assert!(
                info.inputs["properties"]["brand"].is_object(),
                "{}",
                info.key
            );
        }
    }

    #[test]
    fn a_brand_adds_a_stylesheet_and_a_header_and_stays_out_of_the_page_data() {
        let plain = render("blank", json!({ "heading": "Hello" }), "t", Vec::new()).expect("plain");
        assert!(
            plain
                .files
                .iter()
                .all(|file| file.path != brand::STYLE_PATH)
        );

        let inputs = json!({
            "heading": "Hello",
            "brand": { "pack": "generic", "name": "Quokka <Works>", "accent": "#0f766e" },
        });
        let branded = render("blank", inputs.clone(), "t", Vec::new()).expect("branded");
        assert_eq!(
            manifest::check(&branded.manifest, &facts(&branded.files)),
            vec![]
        );
        let style = branded
            .files
            .iter()
            .find(|file| file.path == brand::STYLE_PATH)
            .expect("the brand's stylesheet");
        let style = String::from_utf8(style.bytes.clone()).expect("text");
        assert!(style.contains("#0f766e"), "{style}");
        let page = String::from_utf8(branded.files[0].bytes.clone()).expect("text");
        assert!(page.contains("href=\"brand.css\""));
        assert!(page.contains("Quokka &lt;Works&gt;"), "{page}");
        // The template's script reads its own inputs, not the brand.
        assert!(!page.contains("\"brand\":"), "{page}");
        // The design remembers what was asked, brand included.
        assert_eq!(branded.template.inputs, inputs);

        let problems = render(
            "blank",
            json!({ "heading": "Hello", "brand": { "accent": "red; } body { display: none" } }),
            "t",
            Vec::new(),
        )
        .err()
        .expect("problems");
        assert_eq!(problems[0].at, "template.inputs.brand.accent");
    }

    #[test]
    fn inputs_are_data_in_the_page_never_markup() {
        let rendered = render(
            "blank",
            json!({ "heading": "</script><script>alert(1)</script>" }),
            "<b>title</b>",
            Vec::new(),
        )
        .expect("rendered");
        let page = String::from_utf8(rendered.files[0].bytes.clone()).expect("text");
        assert!(!page.contains("</script><script>alert"));
        assert!(page.contains("\\u003c/script>"));
        assert!(page.contains("<title>&lt;b&gt;title&lt;/b&gt;</title>"));
    }

    #[test]
    fn bad_inputs_say_where() {
        let problems = render(
            "poll",
            json!({ "question": "", "choices": [{ "id": "a b", "label": "x" }] }),
            "t",
            Vec::new(),
        )
        .err()
        .expect("problems");
        let at = problems.iter().map(|p| p.at.as_str()).collect::<Vec<_>>();
        assert!(at.contains(&"template.inputs.question"), "{at:?}");
        assert!(at.contains(&"template.inputs.choices"), "{at:?}");
        assert!(at.contains(&"template.inputs.choices[0].id"), "{at:?}");
        let unknown = render("nope", json!({}), "t", Vec::new())
            .err()
            .expect("problems");
        assert!(unknown[0].message.contains("poll"));
    }

    #[test]
    fn a_sent_file_cannot_replace_one_the_template_makes() {
        let problems = render(
            "blank",
            json!({ "heading": "x" }),
            "t",
            vec![BundleFile::text("App.js", "evil()")],
        )
        .err()
        .expect("problems");
        assert_eq!(problems[0].at, "App.js");
    }
}
