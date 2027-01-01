//! Reuse the Android palette, vector artwork, and strings in HarmonyOS.
use anyhow::{Context, Result, ensure};
use quick_xml::{
    Reader, XmlVersion,
    escape::escape,
    events::{BytesStart, Event},
};
use std::{collections::BTreeMap, fs, path::Path};

const ANDROID_ICONS: &[(&str, &str)] = &[
    ("computer", "ic_computer"),
    ("bell", "ic_bell"),
    ("settings", "ic_settings"),
    ("cloud", "ic_cloud"),
    ("more", "ic_more"),
    ("chevron", "ic_chevron_right"),
    ("refresh", "ic_menu_refresh_cw"),
    ("appearance", "ic_menu_palette"),
    ("user", "ic_menu_user_round"),
    ("eye", "ic_menu_eye"),
    ("eye-off", "ic_menu_eye_off"),
];

const HARMONY_ICONS: &[(&str, &str)] = &[
    ("back", "M12 5l-7 7 7 7M5 12h14"),
    ("close", "M6 6l12 12M6 18 18 6"),
    ("plus", "M12 4v16M4 12h16"),
    ("history", "M4 7v5h5M4 12a8 8 0 1 1 2 5M12 7v5l3 2"),
];

fn attributes(element: &BytesStart<'_>) -> Result<BTreeMap<String, String>> {
    element
        .attributes()
        .map(|attribute| {
            let attribute = attribute?;
            Ok((
                attribute.key.as_ref().to_owned(),
                attribute
                    .normalized_value(XmlVersion::Implicit1_0)?
                    .into_owned(),
            ))
        })
        .collect()
}

fn palette(path: &Path) -> Result<BTreeMap<String, String>> {
    let source = fs::read_to_string(path)?;
    let mut reader = Reader::from_str(&source);
    let mut colors = BTreeMap::new();
    loop {
        match reader.read_event()? {
            Event::Start(element) if element.name().as_ref() == "color" => {
                let attrs = attributes(&element)?;
                let name = attrs.get("name").context("Android color name is missing")?;
                let value = reader.read_text(element.name())?;
                let value = value.trim();
                ensure!(
                    value.starts_with('#')
                        && value.len() == 7
                        && value[1..].bytes().all(|b| b.is_ascii_hexdigit()),
                    "Invalid Android color {name}"
                );
                colors.insert(
                    name.strip_prefix("settings_").unwrap_or(name).to_owned(),
                    value.to_owned(),
                );
            }
            Event::Eof => return Ok(colors),
            _ => {}
        }
    }
}

fn vector_svg(source: &str, fill: &str, text: &str) -> Result<String> {
    let mut reader = Reader::from_str(source);
    let mut svg = String::new();
    loop {
        match reader.read_event()? {
            Event::Start(element) if element.name().as_ref() == "vector" => {
                let attrs = attributes(&element)?;
                let width = attrs
                    .get("android:viewportWidth")
                    .context("Vector width is missing")?;
                let height = attrs
                    .get("android:viewportHeight")
                    .context("Vector height is missing")?;
                svg = format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {} {}">"#,
                    escape(width),
                    escape(height)
                );
            }
            Event::Empty(element) if element.name().as_ref() == "path" => {
                let attrs = attributes(&element)?;
                let data = attrs
                    .get("android:pathData")
                    .context("Vector path is missing")?;
                let fill = if attrs
                    .get("android:fillColor")
                    .is_some_and(|color| color != "#00000000")
                {
                    fill
                } else {
                    "none"
                };
                svg.push_str(&format!(r#"<path d="{}" fill="{fill}""#, escape(data)));
                if attrs.contains_key("android:strokeColor") {
                    svg.push_str(&format!(r#" stroke="{text}""#));
                }
                for (android, name) in [
                    ("android:strokeWidth", "stroke-width"),
                    ("android:strokeLineCap", "stroke-linecap"),
                    ("android:strokeLineJoin", "stroke-linejoin"),
                ] {
                    if let Some(value) = attrs.get(android) {
                        svg.push_str(&format!(r#" {name}="{}""#, escape(value)));
                    }
                }
                svg.push_str("/>");
            }
            Event::Eof => break,
            _ => {}
        }
    }
    ensure!(
        svg.starts_with("<svg ") && svg.contains("<path "),
        "Missing Android vector artwork"
    );
    svg.push_str("</svg>");
    Ok(svg)
}

pub(super) fn prepare(root: &Path, destination: &Path) -> Result<()> {
    let android = root.join("mobile/android");
    let ui = destination.join("ui");
    for (mode, values, brand) in [
        ("light", "values", "icon-ui.png"),
        ("dark", "values-night", "icon-ui-dark.png"),
    ] {
        let target = ui.join(mode);
        fs::create_dir_all(&target)?;
        let colors = palette(&android.join("res").join(values).join("colors.xml"))?;
        fs::write(
            ui.join(format!("{mode}.json")),
            serde_json::to_vec(&colors)?,
        )?;
        let text = colors
            .get("text")
            .context("Android text color is missing")?;
        let surface = colors
            .get("surface")
            .context("Android surface color is missing")?;
        for &(name, source) in ANDROID_ICONS {
            let fill = if name == "settings" { surface } else { text };
            let vector =
                fs::read_to_string(android.join("res/drawable").join(format!("{source}.xml")))?;
            fs::write(
                target.join(format!("{name}.svg")),
                vector_svg(&vector, fill, text)?,
            )?;
        }
        for &(name, data) in HARMONY_ICONS {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{data}" fill="none" stroke="{text}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
            );
            fs::write(target.join(format!("{name}.svg")), svg)?;
        }
        fs::copy(root.join("web").join(brand), target.join("brand.png"))?;
    }
    let java =
        fs::read_to_string(android.join("src/io/github/try2love/codexbridge/MobileStrings.java"))?;
    let pairs =
        regex::Regex::new(r#"values\.put\(\s*("(?:[^"\\]|\\.)*")\s*,\s*("(?:[^"\\]|\\.)*")\s*\)"#)?;
    let mut english: BTreeMap<String, String> = serde_json::from_slice(&fs::read(
        root.join("mobile/harmony/entry/src/main/resources/rawfile/native-en.json"),
    )?)?;
    ensure!(pairs.is_match(&java), "Missing Android translations");
    for pair in pairs.captures_iter(&java) {
        english.insert(
            serde_json::from_str(&pair[1])?,
            serde_json::from_str(&pair[2])?,
        );
    }
    fs::write(ui.join("en.json"), serde_json::to_vec(&english)?)?;
    for provider in ["codex", "claude", "deepseek", "zcode", "antigravity"] {
        let name = format!("{provider}.png");
        fs::copy(root.join("web/client-icons").join(&name), ui.join(&name))?;
    }
    Ok(())
}
