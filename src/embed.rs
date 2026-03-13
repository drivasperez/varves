use anyhow::{Context, Result};

const TEMPLATE: &str = include_str!("../vis/template.html");

/// Placeholder that will be replaced with the real JSON data.
const DATA_PLACEHOLDER: &str = r#"<script id="varves-data" type="application/json">
{}"#;

/// Embed aggregated JSON data into the HTML template.
pub fn embed_in_template(json_data: &str) -> String {
    let replacement = format!(
        "<script id=\"varves-data\" type=\"application/json\">\n{}",
        json_data
    );
    TEMPLATE.replacen(DATA_PLACEHOLDER, &replacement, 1)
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
    Ok(result)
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
