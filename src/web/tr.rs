//! Template access to the UI texts in `locales/*.yml`.

use super::i18n::Lang;

/// Handed to every template as `t`: `{{ t.get("nav_feeds") }}`.
#[derive(Debug, Clone, Copy)]
pub struct Tr(pub Lang);

impl Tr {
    pub fn get(&self, key: &'static str) -> &'static str {
        self.0.t(key)
    }
}

impl Tr {
    /// The `kb.*` texts (keyboard shortcut help in `static/app.js`) as a
    /// JSON object without the prefix, safe to embed in a `<script>` block.
    pub fn kb_json(&self) -> String {
        let mut map = serde_json::Map::new();
        if let Some(msgs) = crate::_rust_i18n_backend().messages_for_locale(self.0.code()) {
            for (k, v) in msgs {
                if let Some(k) = k.strip_prefix("kb.") {
                    map.insert(k.to_string(), v.into_owned().into());
                }
            }
        }
        serde_json::Value::Object(map)
            .to_string()
            .replace('<', "\\u003c")
    }
}
