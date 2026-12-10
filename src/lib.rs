//! oxwire – self-hosted feed aggregator with an MCP interface.

pub mod app;
pub mod auth;
pub mod boilerplate;
pub mod config;
pub mod db;
pub mod digest;
pub mod discover;
pub mod error;
pub mod fulltext;
pub mod greader;
pub mod llm;
pub mod mcp;
pub mod opml;
pub mod poller;
pub mod push;
pub mod text;
pub mod util;
pub mod web;

rust_i18n::i18n!("locales", fallback = "en");
