//! A brand for a design made from a built-in template (AWD-340): a name
//! and a logo above it, its colours, its corners and its type. It goes in
//! any template's inputs as `brand`, starts from a pack and replaces what
//! it names.
//!
//! A brand is data, never style text: each colour is checked as `#rgb` or
//! `#rrggbb`, the font is one of a few stacks every device has (nothing is
//! downloaded), and the logo is a picture sent with the design. The
//! stylesheet it becomes is written here from those values alone.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

use super::{BundleFile, manifest::Problem};

/// The file a brand's style is written to.
pub(super) const STYLE_PATH: &str = "brand.css";

const MAX_NAME: usize = 60;
const MAX_RADIUS: u8 = 24;
const LOGO_TYPES: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

/// How a design made from a template looks. Every value is optional; what
/// is left out comes from the pack.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactBrand")]
pub struct Brand {
    /// The pack to start from: `workspace` (the default: the look of the
    /// workspace of whoever opens it, light or dark) or `generic` (a fixed
    /// neutral look, for a design shown outside the workspace).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<String>,
    /// A name shown above the design, up to 60 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The path of a picture sent in `files` (png, jpg, gif or webp),
    /// shown beside the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    /// Buttons, links and what is picked. Colours are `#rgb` or `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Text on the accent colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_text: Option<String>,
    /// The page behind everything. Setting it, `surface` or `text` needs
    /// `scheme`, so the design reads the same in a light and a dark app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    /// Cards and fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Quieter text, such as hints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muted: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<String>,
    /// `light` or `dark`: what the colours above were chosen for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    /// `system`, `serif`, `rounded` or `mono`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Corner radius in pixels, 0 to 24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<u8>,
}

/// A pack as it is listed.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactBrandPack")]
pub struct PackInfo {
    pub key: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// The values it sets, in the shape of `brand`.
    pub values: Brand,
}

fn generic() -> Brand {
    let colour = |value: &str| Some(value.to_owned());
    Brand {
        accent: colour("#1d4ed8"),
        accent_text: colour("#ffffff"),
        background: colour("#ffffff"),
        surface: colour("#f5f5f4"),
        text: colour("#1c1917"),
        muted: colour("#57534e"),
        border: colour("#d6d3d1"),
        scheme: Some("light".to_owned()),
        font: Some("system".to_owned()),
        radius: Some(8),
        ..Brand::default()
    }
}

/// The packs a brand can start from.
pub fn packs() -> Vec<PackInfo> {
    vec![
        PackInfo {
            key: "workspace",
            title: "Workspace",
            description: "The look of the workspace of whoever opens the design, light or \
                          dark. The default.",
            values: Brand::default(),
        },
        PackInfo {
            key: "generic",
            title: "Generic",
            description: "A fixed neutral look that doesn't follow anyone's workspace, for \
                          a design shown outside it. Replace its accent, name and logo \
                          with your own.",
            values: generic(),
        },
    ]
}

/// The JSON Schema of a brand, as each template's inputs take it.
pub(super) fn schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(Brand)).unwrap_or(serde_json::Value::Null)
}

fn problem(at: &str, message: impl Into<String>) -> Problem {
    Problem {
        at: format!("template.inputs.brand.{at}"),
        message: message.into(),
    }
}

/// `#rgb` or `#rrggbb` as its three channels.
fn channels(colour: &str) -> Option<[u8; 3]> {
    let hex = colour.strip_prefix('#')?;
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |at: usize| u8::from_str_radix(&hex[at..=at], 16).ok();
    match hex.len() {
        3 => Some([digit(0)? * 17, digit(1)? * 17, digit(2)? * 17]),
        6 => Some([
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
        ]),
        _ => None,
    }
}

/// How bright a colour reads, from 0 (black) to 1 (white).
fn luminance(colour: [u8; 3]) -> f64 {
    let channel = |value: u8| {
        let value = f64::from(value) / 255.0;
        if value <= 0.039_28 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(colour[0]) + 0.7152 * channel(colour[1]) + 0.0722 * channel(colour[2])
}

/// The contrast between two colours, from 1 (the same) to 21.
fn contrast(one: [u8; 3], other: [u8; 3]) -> f64 {
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

/// The font stacks a brand can name. None is fetched from anywhere.
fn font_stack(font: &str) -> Option<&'static str> {
    Some(match font {
        "system" => "system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif",
        "serif" => "Georgia, 'Iowan Old Style', 'Times New Roman', serif",
        "rounded" => "ui-rounded, 'SF Pro Rounded', 'Nunito', 'Segoe UI', system-ui, sans-serif",
        "mono" => "ui-monospace, 'SF Mono', Menlo, Consolas, monospace",
        _ => return None,
    })
}

/// A brand read from a template's inputs and checked, with its pack's
/// values filled in.
#[derive(Clone, Debug, Default)]
pub(super) struct Checked {
    name: Option<String>,
    logo: Option<String>,
    colours: Vec<(&'static str, String)>,
    scheme: Option<&'static str>,
    font: Option<&'static str>,
    radius: Option<u8>,
}

impl Checked {
    /// Whether it changes anything about the design.
    pub(super) fn is_plain(&self) -> bool {
        self.name.is_none()
            && self.logo.is_none()
            && self.colours.is_empty()
            && self.scheme.is_none()
            && self.font.is_none()
            && self.radius.is_none()
    }

    /// The stylesheet: the design's variables, set over whatever the
    /// viewer's theme hands the frame. Every value in it was checked.
    pub(super) fn style(&self) -> String {
        let mut css = String::from("/* The brand this design was made with. */\n");
        let mut root = String::new();
        for (name, colour) in &self.colours {
            root.push_str(&format!("  --{name}: {colour} !important;\n"));
        }
        if let Some(radius) = self.radius {
            root.push_str(&format!("  --radius: {radius}px !important;\n"));
        }
        if let Some(scheme) = self.scheme {
            root.push_str(&format!("  color-scheme: {scheme} !important;\n"));
        }
        if !root.is_empty() {
            css.push_str(&format!(":root, :root[data-theme] {{\n{root}}}\n"));
        }
        if let Some(font) = self.font {
            css.push_str(&format!(
                "body, button, input, textarea, select {{ font-family: {font}; }}\n"
            ));
        }
        css.push_str(
            ".brand { display: flex; align-items: center; gap: 10px; max-width: 720px; \
             margin: 0 auto; padding: 20px 20px 0; font-weight: 600; }\n\
             .brand img { display: block; height: 28px; width: auto; max-width: 160px; }\n",
        );
        css
    }

    /// The line above the design: the logo and the name. Empty without
    /// either.
    pub(super) fn header(&self) -> String {
        if self.name.is_none() && self.logo.is_none() {
            return String::new();
        }
        let escaped = |text: &str| {
            text.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
        };
        let logo = self.logo.as_deref().map_or_else(String::new, |path| {
            format!("<img src=\"{}\" alt=\"\">", escaped(path))
        });
        let name = self.name.as_deref().map_or_else(String::new, |name| {
            format!("<span>{}</span>", escaped(name))
        });
        format!("<header class=\"brand\">{logo}{name}</header>\n")
    }
}

/// Takes `brand` out of a template's inputs and checks it against the
/// files sent along. Inputs without one make a plain brand.
pub(super) fn take(
    inputs: &mut serde_json::Value,
    files: &[BundleFile],
) -> Result<Checked, Vec<Problem>> {
    let Some(given) = inputs
        .as_object_mut()
        .and_then(|object| object.remove("brand"))
    else {
        return Ok(Checked::default());
    };
    if given.is_null() {
        return Ok(Checked::default());
    }
    let given: Brand = serde_json::from_value(given).map_err(|error| {
        vec![Problem {
            at: "template.inputs.brand".into(),
            message: format!("{error}. artifact_template_list says what a brand takes."),
        }]
    })?;
    let mut problems = Vec::new();
    let pack = match given.pack.as_deref().unwrap_or("workspace") {
        "workspace" => Brand::default(),
        "generic" => generic(),
        other => {
            problems.push(problem(
                "pack",
                format!("There is no pack “{other}”. The packs are workspace and generic."),
            ));
            Brand::default()
        }
    };
    let pick = |own: &Option<String>, packed: &Option<String>| own.clone().or(packed.clone());

    let mut checked = Checked::default();
    if let Some(name) = &given.name {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() || name.chars().count() > MAX_NAME {
            problems.push(problem("name", format!("Give 1 to {MAX_NAME} characters.")));
        } else {
            checked.name = Some(name);
        }
    }
    if let Some(logo) = &given.logo {
        let sent = files
            .iter()
            .find(|file| file.path.eq_ignore_ascii_case(logo));
        let picture = logo
            .rsplit_once('.')
            .is_some_and(|(_, extension)| LOGO_TYPES.contains(&extension.to_lowercase().as_str()));
        match sent {
            Some(file) if picture => checked.logo = Some(file.path.clone()),
            Some(_) => problems.push(problem(
                "logo",
                "A logo is a png, jpg, gif or webp picture.",
            )),
            None => problems.push(problem(
                "logo",
                format!("There is no file “{logo}” in files. Send the picture with the design."),
            )),
        }
    }
    let colours = [
        ("accent", "accent", pick(&given.accent, &pack.accent)),
        (
            "accent-text",
            "accentText",
            pick(&given.accent_text, &pack.accent_text),
        ),
        (
            "bg",
            "background",
            pick(&given.background, &pack.background),
        ),
        ("surface", "surface", pick(&given.surface, &pack.surface)),
        ("text", "text", pick(&given.text, &pack.text)),
        ("muted", "muted", pick(&given.muted, &pack.muted)),
        ("border", "border", pick(&given.border, &pack.border)),
    ];
    let mut read = Vec::new();
    for (variable, field, colour) in colours {
        let Some(colour) = colour else { continue };
        match channels(&colour) {
            Some(value) => {
                read.push((variable, value));
                checked.colours.push((variable, colour.to_lowercase()));
            }
            None => problems.push(problem(
                field,
                "Give a colour as #rgb or #rrggbb, such as #1d4ed8.",
            )),
        }
    }
    let of = |variable: &str| {
        read.iter()
            .find(|(name, _)| *name == variable)
            .map(|(_, value)| *value)
    };
    match pick(&given.scheme, &pack.scheme).as_deref() {
        Some("light") => checked.scheme = Some("light"),
        Some("dark") => checked.scheme = Some("dark"),
        Some(_) => problems.push(problem("scheme", "Give light or dark, or leave it out.")),
        None => {
            // Without a scheme the design follows the viewer, light or
            // dark, and a page colour chosen for one would be unreadable
            // in the other.
            if ["bg", "surface", "text", "muted", "border"]
                .iter()
                .any(|variable| of(variable).is_some())
            {
                problems.push(problem(
                    "scheme",
                    "Say which the page colours were chosen for: light or dark. Without it \
                     the design follows each viewer's theme, and only accent and accentText \
                     can be set.",
                ));
            }
        }
    }
    // What can be read is checked where both colours are known.
    if let (Some(text), Some(background)) = (of("text"), of("bg"))
        && contrast(text, background) < 4.5
    {
        problems.push(problem(
            "text",
            "This is hard to read on the background. Pick colours further apart (a \
             contrast of at least 4.5 to 1).",
        ));
    }
    if let (Some(text), Some(accent)) = (of("accent-text"), of("accent"))
        && contrast(text, accent) < 3.0
    {
        problems.push(problem(
            "accentText",
            "This is hard to read on the accent colour. Pick colours further apart (a \
             contrast of at least 3 to 1).",
        ));
    }
    if let Some(font) = pick(&given.font, &pack.font) {
        match font_stack(&font) {
            Some(stack) => checked.font = Some(stack),
            None => problems.push(problem("font", "Give system, serif, rounded or mono.")),
        }
    }
    match given.radius.or(pack.radius) {
        Some(radius) if radius <= MAX_RADIUS => checked.radius = Some(radius),
        Some(_) => problems.push(problem("radius", format!("Give 0 to {MAX_RADIUS} pixels."))),
        None => {}
    }
    if problems.is_empty() {
        Ok(checked)
    } else {
        Err(problems)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn checked(brand: serde_json::Value, files: &[BundleFile]) -> Result<Checked, Vec<Problem>> {
        let mut inputs = json!({"heading": "Plan", "brand": brand});
        let brand = take(&mut inputs, files);
        // The template reads its inputs without the brand.
        assert_eq!(inputs, json!({"heading": "Plan"}));
        brand
    }

    #[test]
    fn inputs_without_a_brand_change_nothing() {
        let mut inputs = json!({"heading": "Plan"});
        let brand = take(&mut inputs, &[]).expect("plain");
        assert!(brand.is_plain());
        assert_eq!(brand.header(), "");
        assert!(checked(json!({}), &[]).expect("empty").is_plain());
    }

    #[test]
    fn a_brand_becomes_a_stylesheet_of_checked_values_only() {
        let logo = BundleFile::text("Logo.png", "not really a picture");
        let brand = checked(
            json!({"pack": "generic", "name": "  North <Co>  ", "logo": "logo.png",
                   "accent": "#B4532A", "font": "rounded", "radius": 14}),
            &[logo],
        )
        .expect("a brand");
        let css = brand.style();
        assert!(css.contains("--accent: #b4532a !important;"), "{css}");
        assert!(css.contains("--bg: #ffffff !important;"), "{css}");
        assert!(css.contains("--radius: 14px !important;"), "{css}");
        assert!(css.contains("color-scheme: light !important;"), "{css}");
        assert!(css.contains("ui-rounded"), "{css}");
        // The name is text, and the logo is the file as it was sent.
        assert_eq!(
            brand.header(),
            "<header class=\"brand\"><img src=\"Logo.png\" alt=\"\">\
             <span>North &lt;Co&gt;</span></header>\n"
        );
    }

    #[test]
    fn style_text_never_passes_as_a_value() {
        for (field, value) in [
            (
                "accent",
                json!("red; background: url(https://example.test/x)"),
            ),
            ("accent", json!("#12345")),
            ("background", json!("#fff}body{display:none")),
            ("font", json!("Comic Sans, url(https://example.test/font)")),
            ("scheme", json!("light; --x: 1")),
            ("pack", json!("home")),
            ("radius", json!(40)),
        ] {
            let found = checked(json!({"scheme": "light", field: value}), &[]);
            let problems = found.expect_err(field);
            assert!(
                problems
                    .iter()
                    .any(|problem| problem.at == format!("template.inputs.brand.{field}")),
                "{field}: {problems:?}"
            );
        }
        let unknown = checked(json!({"css": "body{}"}), &[]).expect_err("an unknown field");
        assert_eq!(unknown[0].at, "template.inputs.brand");
    }

    #[test]
    fn page_colours_need_a_scheme_and_must_be_readable() {
        let follows = checked(json!({"accent": "#1d4ed8", "accentText": "#fff"}), &[]);
        assert!(follows.is_ok(), "{follows:?}");
        let unsaid = checked(json!({"background": "#101010"}), &[]).expect_err("no scheme");
        assert_eq!(unsaid[0].at, "template.inputs.brand.scheme");
        let faint = checked(
            json!({"scheme": "light", "background": "#ffffff", "text": "#cccccc"}),
            &[],
        )
        .expect_err("faint text");
        assert_eq!(faint[0].at, "template.inputs.brand.text");
        let faint = checked(json!({"accent": "#ffee00", "accentText": "#ffffff"}), &[])
            .expect_err("faint accent text");
        assert_eq!(faint[0].at, "template.inputs.brand.accentText");
    }

    #[test]
    fn a_logo_is_a_picture_sent_with_the_design() {
        let missing = checked(json!({"logo": "logo.png"}), &[]).expect_err("not sent");
        assert_eq!(missing[0].at, "template.inputs.brand.logo");
        let script = BundleFile::text("logo.svg", "<svg onload=\"alert(1)\"/>");
        let active = checked(json!({"logo": "logo.svg"}), &[script]).expect_err("an svg");
        assert!(active[0].message.contains("png"), "{active:?}");
    }

    #[test]
    fn every_pack_is_a_brand_that_passes_its_own_checks() {
        for pack in packs() {
            let brand = checked(json!({"pack": pack.key}), &[]);
            assert!(brand.is_ok(), "{}: {brand:?}", pack.key);
            let values = serde_json::to_value(&pack.values).expect("values");
            assert!(checked(values, &[]).is_ok(), "{}", pack.key);
        }
    }

    #[test]
    fn the_example_pack_in_the_repository_is_a_brand_that_passes() {
        let example: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../examples/brand-packs/home-style.json"
        ))
        .expect("json");
        let mut inputs = json!({ "heading": "Hello", "brand": example });
        let checked = take(&mut inputs, &[]).expect("a brand that passes");
        assert!(!checked.is_plain());
        assert!(checked.style().contains("#fbf6ee"));
        assert!(inputs.get("brand").is_none());
    }
}
