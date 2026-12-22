//! Static files, compiled into the binary.
//!
//! Browsers cache them for good, so every reference carries
//! `?v=<`[`ASSET_VERSION`]`>`, a hash of the files: it changes whenever one of
//! them does, also between images that share a version number.

use std::sync::LazyLock;

use axum::{
    extract::Path,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};

macro_rules! asset {
    ($name:literal, $ctype:literal) => {
        (
            $name,
            $ctype,
            include_bytes!(concat!("../../static/", $name)).as_slice(),
        )
    };
}

/// Name, content type and content of every file below `/static/`.
const ASSETS: &[(&str, &str, &[u8])] = &[
    asset!("app.css", "text/css; charset=utf-8"),
    asset!("app.js", "text/javascript; charset=utf-8"),
    asset!("apple-touch-icon.png", "image/png"),
    asset!("favicon.svg", "image/svg+xml"),
    asset!("htmx.min.js", "text/javascript; charset=utf-8"),
    asset!("icon-192.png", "image/png"),
    asset!("icon-512.png", "image/png"),
    asset!("icon-maskable-512.png", "image/png"),
    asset!("logo.svg", "image/svg+xml"),
    asset!("manifest.webmanifest", "application/manifest+json"),
];

const MANIFEST: &str = "manifest.webmanifest";

/// Cache key of the static files (FNV-1a over all of them).
pub static ASSET_VERSION: LazyLock<String> = LazyLock::new(|| {
    let hash = ASSETS
        .iter()
        .flat_map(|(_, _, content)| content.iter())
        .fold(0xcbf29ce484222325_u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
        });
    format!("{hash:x}")
});

/// `text` with the cache key on every quoted `/static/` URL.
pub fn versioned(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 128);
    let mut rest = text;
    while let Some(i) = rest.find("\"/static/") {
        let end = rest[i + 1..].find('"').map_or(rest.len(), |j| i + 1 + j);
        out.push_str(&rest[..end]);
        out.push_str("?v=");
        out.push_str(&ASSET_VERSION);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

pub async fn static_file(Path(name): Path<String>) -> Response {
    let Some(&(_, ctype, content)) = ASSETS.iter().find(|(n, ..)| *n == name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // The manifest has a fixed URL that Chrome re-reads to update an installed
    // app, so it must be revalidated.
    let cache = if name == MANIFEST {
        "no-cache"
    } else {
        "public, max-age=604800, immutable"
    };
    let headers = [
        (header::CONTENT_TYPE, ctype),
        (header::CACHE_CONTROL, cache),
    ];
    // Both can refer to other static files (icons, fonts).
    if name == MANIFEST || name.ends_with(".css") {
        return (headers, versioned(&String::from_utf8_lossy(content))).into_response();
    }
    (headers, content).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_static_file_is_listed() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/static");
        for file in std::fs::read_dir(dir).unwrap() {
            let name = file.unwrap().file_name().into_string().unwrap();
            // Served from the root and never cached.
            if name != "sw.js" {
                assert!(ASSETS.iter().any(|(n, ..)| *n == name), "{name} missing");
            }
        }
    }

    #[test]
    fn urls_carry_the_cache_key() {
        let v = ASSET_VERSION.as_str();
        assert_eq!(
            versioned(r#"a "/static/x.png" b url("/static/y.woff2") c"#),
            format!(r#"a "/static/x.png?v={v}" b url("/static/y.woff2?v={v}") c"#)
        );
        let (.., manifest) = ASSETS.iter().find(|(n, ..)| *n == MANIFEST).unwrap();
        let manifest = versioned(std::str::from_utf8(manifest).unwrap());
        let manifest: serde_json::Value = serde_json::from_str(&manifest).unwrap();
        let icons = manifest["icons"].as_array().unwrap();
        assert!(!icons.is_empty());
        for i in icons {
            let src = i["src"].as_str().unwrap();
            assert!(src.ends_with(&format!("?v={v}")), "{src}");
        }
    }
}
