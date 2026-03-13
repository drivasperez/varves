use anyhow::{Context, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};

const TEMPLATE: &str = include_str!("../vis/template.html");

/// Placeholder that will be replaced with the real JSON data.
const DATA_PLACEHOLDER: &str = r#"<script id="varves-data" type="application/json">
{}"#;

/// Images embedded at compile time as raw bytes.
const IMAGES: &[(&str, &str, &[u8])] = &[
    ("img/baumkirchen.jpg", "image/jpeg", include_bytes!("../vis/img/baumkirchen.jpg")),
    ("img/sandend-bay.jpg", "image/jpeg", include_bytes!("../vis/img/sandend-bay.jpg")),
    ("img/baumkirchen-macro.jpg", "image/jpeg", include_bytes!("../vis/img/baumkirchen-macro.jpg")),
    ("img/brazil-varvito.jpg", "image/jpeg", include_bytes!("../vis/img/brazil-varvito.jpg")),
    ("img/de-geer-diagram.png", "image/png", include_bytes!("../vis/img/de-geer-diagram.png")),
    ("img/brandenburg.jpg", "image/jpeg", include_bytes!("../vis/img/brandenburg.jpg")),
];

/// Replace `src="img/..."` references with inline base64 data URIs.
// r[impl embed.image-inlining]
fn inline_images(html: &str) -> String {
    let mut result = html.to_string();
    for &(path, mime, bytes) in IMAGES {
        let data_uri = format!("data:{};base64,{}", mime, BASE64.encode(bytes));
        let src_attr = format!("src=\"{}\"", path);
        let replacement = format!("src=\"{}\"", data_uri);
        result = result.replace(&src_attr, &replacement);
    }
    result
}

/// Embed aggregated JSON data into the HTML template.
// r[impl embed.template-injection]
pub fn embed_in_template(json_data: &str) -> String {
    let replacement = format!(
        "<script id=\"varves-data\" type=\"application/json\">\n{}",
        json_data
    );
    let html = TEMPLATE.replacen(DATA_PLACEHOLDER, &replacement, 1);
    inline_images(&html)
}

/// Embed aggregated JSON data into an existing HTML file.
#[allow(dead_code)]
pub fn embed_in_file(html_path: &std::path::Path, json_data: &str) -> Result<String> {
    let html = std::fs::read_to_string(html_path)
        .with_context(|| format!("cannot read {}", html_path.display()))?;

    let start_marker = "<script id=\"varves-data\" type=\"application/json\">";
    let end_marker = "</script>";

    let start_pos = html
        .find(start_marker)
        .context("cannot find <script id=\"varves-data\"> in HTML")?;
    let after_start = start_pos + start_marker.len();
    let end_pos = html[after_start..]
        .find(end_marker)
        .map(|p| p + after_start)
        .context("cannot find closing </script> for varves-data")?;

    let mut result = String::with_capacity(html.len() + json_data.len());
    result.push_str(&html[..after_start]);
    result.push('\n');
    result.push_str(json_data);
    result.push('\n');
    result.push_str(&html[end_pos..]);
    Ok(inline_images(&result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embed_in_template_produces_valid_html() {
        let json = r#"{"months": []}"#;
        let html = embed_in_template(json);
        assert!(html.contains(r#"<script id="varves-data" type="application/json">"#));
        assert!(html.contains(r#"{"months": []}"#));
        assert!(html.contains("</html>"));
        // Should no longer contain the placeholder.
        assert!(!html.contains("\n{}"));
    }

    #[test]
    fn embed_in_template_inlines_images() {
        let json = r#"{"months": []}"#;
        let html = embed_in_template(json);
        // No raw img/... paths should remain.
        assert!(!html.contains(r#"src="img/"#), "found un-inlined image src");
        // Should contain base64 data URIs.
        assert!(html.contains("data:image/jpeg;base64,"));
        assert!(html.contains("data:image/png;base64,"));
    }

    #[test]
    fn embed_in_file_replaces_data() {
        let html = r#"<html>
<script id="varves-data" type="application/json">
{"old": true}
</script>
<script>console.log("app")</script>
</html>"#;
        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), html).unwrap();

        let result = embed_in_file(tmp.path(), r#"{"new": true}"#).unwrap();
        assert!(result.contains(r#"{"new": true}"#));
        assert!(!result.contains(r#"{"old": true}"#));
        assert!(result.contains("console.log"));
    }
}
