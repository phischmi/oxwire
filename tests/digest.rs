//! Structured digests: layout snapshot, digest feed for reader apps, web view.

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use oxwire::{
    app::AppState,
    db,
    digest::{
        AckStatus, DigestService,
        doc::{DigestInput, InvalidDigest, ItemInput, SectionInput},
    },
};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

fn item(headline: &str, ids: &[i64]) -> ItemInput {
    ItemInput {
        headline: headline.into(),
        text: format!("Text zu {headline}."),
        article_ids: ids.to_vec(),
        ..Default::default()
    }
}

fn section(topic: &str, items: Vec<ItemInput>) -> SectionInput {
    SectionInput {
        topic: topic.into(),
        items,
    }
}

async fn add_article(db: &db::Db, feed: i64, key: &str, image: Option<&str>) -> i64 {
    let mut conn = db.acquire().await.unwrap();
    db::articles::insert(
        &mut conn,
        feed,
        &db::articles::NewArticle {
            dedup_key: key.into(),
            title: format!("Artikel {key}"),
            summary: "Teaser".into(),
            url: Some(format!("https://news.example/{key}")),
            image_url: image.map(str::to_string),
            ..Default::default()
        },
        db::articles::InitialStatus::Open,
    )
    .await
    .unwrap();
    sqlx::query_scalar("SELECT last_insert_rowid()")
        .fetch_one(&mut *conn)
        .await
        .unwrap()
}

#[tokio::test]
async fn digest_is_resolved_ordered_and_published() {
    let t = common::setup().await;
    let s = DigestService::new(t.db.clone(), t.cfg.clone());
    db::topics::create(&t.db, "Politik", "", 1).await.unwrap();
    db::topics::create(&t.db, "Wirtschaft", "", 0)
        .await
        .unwrap();
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let a = add_article(&t.db, feed, "a", Some("https://img.example/a.jpg")).await;
    let b = add_article(&t.db, feed, "b", None).await;
    let c = add_article(&t.db, feed, "c", Some("https://img.example/c.jpg")).await;
    let batch = s.create_batch(None).await.unwrap();
    assert_eq!(batch.batch_size, 3);

    let input = DigestInput {
        title: Some("  Große   Lage  ".into()),
        intro: Some("Kurzer Überblick.".into()),
        sections: vec![
            section("Other", vec![item("Rest", &[c])]),
            section("politik", vec![item("Wahl", &[b, a, 9999])]),
            section("Kultur", vec![item("Kino", &[])]),
            section("Wirtschaft", vec![item("Börse", &[a])]),
            section("Politik", vec![item("", &[c]), item("", &[])]),
        ],
    };
    let r = s
        .ack_batch(batch.batch_id.as_deref().unwrap(), Some(&input), "mcp")
        .await
        .unwrap();
    assert_eq!(r.status, AckStatus::Acknowledged);
    assert_eq!(r.acked_now, 3);
    assert_eq!(
        r.digest_url.as_deref(),
        Some("http://localhost:8080/digests/1")
    );
    assert!(
        r.warnings.iter().any(|w| w.contains("9999")),
        "{:?}",
        r.warnings
    );

    let d = db::digests::get(&t.db, 1).await.unwrap().unwrap();
    let doc = d.doc().unwrap();
    assert_eq!(doc.title, "Große Lage");
    let topics: Vec<&str> = doc.sections.iter().map(|s| s.topic.as_str()).collect();
    assert_eq!(topics, ["Wirtschaft", "Politik", "Kultur", "Other"]);
    // Sections with the same topic are merged; a missing headline is taken
    // from the first source.
    let politik = &doc.sections[1];
    let heads: Vec<&str> = politik.items.iter().map(|i| i.headline.as_str()).collect();
    assert_eq!(heads, ["Wahl", "Artikel c"]);
    // Pictures: first source with an image that was not used before.
    assert_eq!(
        doc.sections[0].items[0].image.as_deref(),
        Some("https://img.example/a.jpg")
    );
    assert_eq!(politik.items[0].image, None, "image of a already used");
    assert_eq!(
        politik.items[0]
            .sources
            .iter()
            .map(|s| s.article_id)
            .collect::<Vec<_>>(),
        [b, a]
    );
    assert!(d.content.starts_with("# Große Lage"));

    // Digest feed: one acknowledged, unread entry with the rendered HTML.
    let digest_feed = db::feeds::overview_all(&t.db)
        .await
        .unwrap()
        .into_iter()
        .find(|o| o.feed.is_digest())
        .expect("digest feed created");
    assert_eq!(digest_feed.feed.display_name(), "oxwire Digest");
    assert_eq!(digest_feed.unread_count, 1);
    assert_eq!(digest_feed.open_count, 0);
    let (title, url, html, image, ft): (String, String, String, Option<String>, Option<i64>) =
        sqlx::query_as(
            "SELECT title, url, content_html, image_url, fulltext_state FROM articles
             WHERE feed_id = ?",
        )
        .bind(digest_feed.feed.id)
        .fetch_one(&t.db)
        .await
        .unwrap();
    assert_eq!(title, "Große Lage");
    assert_eq!(url, "http://localhost:8080/digests/1");
    assert!(html.contains("<h2>Wirtschaft</h2>"), "{html}");
    assert!(html.contains("https://img.example/a.jpg"));
    assert!(html.contains("href=\"https://news.example/b\""));
    assert_eq!(image.as_deref(), Some("https://img.example/a.jpg"));
    assert!(ft.is_some(), "never fetched for full text");

    // Hidden from everything that deals with real feeds.
    assert!(
        db::feeds::list(&t.db)
            .await
            .unwrap()
            .iter()
            .all(|f| !f.is_digest())
    );
    assert!(
        db::feeds::overview(&t.db)
            .await
            .unwrap()
            .iter()
            .all(|o| !o.feed.is_digest())
    );
    assert!(
        db::feeds::due(&t.db, 60, i64::MAX / 4)
            .await
            .unwrap()
            .iter()
            .all(|f| !f.is_digest())
    );
    assert!(
        db::articles::search(&t.db, "Wirtschaft", 0, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(s.create_batch(None).await.unwrap().batch_size, 0);

    // A second digest goes into the same feed.
    add_article(&t.db, feed, "d", None).await;
    let b2 = s.create_batch(None).await.unwrap();
    let id2 = b2.batch_id.unwrap();
    s.ack_batch(&id2, Some(&common::digest("Politik", "Neu", &[])), "mcp")
        .await
        .unwrap();
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM articles WHERE feed_id = ?")
        .bind(digest_feed.feed.id)
        .fetch_one(&t.db)
        .await
        .unwrap();
    assert_eq!(n, 2);

    // Deleting a digest also removes its feed entry.
    db::digests::delete(&t.db, 1).await.unwrap();
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM articles WHERE feed_id = ?")
        .bind(digest_feed.feed.id)
        .fetch_one(&t.db)
        .await
        .unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn unusable_digest_acknowledges_nothing() {
    let t = common::setup().await;
    let s = DigestService::new(t.db.clone(), t.cfg.clone());
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    common::add_articles(&t.db, feed, "x", 2).await;
    let id = s.create_batch(None).await.unwrap().batch_id.unwrap();

    for bad in [
        DigestInput::default(),
        DigestInput {
            sections: vec![section("Politik", vec![item("  ", &[])])],
            ..Default::default()
        },
    ] {
        let e = s.ack_batch(&id, Some(&bad), "mcp").await.unwrap_err();
        assert!(e.downcast_ref::<InvalidDigest>().is_some(), "{e:#}");
    }
    assert_eq!(s.count_pending().await.unwrap(), 2);
    let r = s.ack_batch(&id, None, "mcp").await.unwrap();
    assert_eq!(r.acked_now, 2);
    assert!(r.digest_url.is_none());
}

#[tokio::test]
async fn web_view_shows_cards_with_pictures() {
    let t = common::setup().await;
    let s = DigestService::new(t.db.clone(), t.cfg.clone());
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let a = add_article(&t.db, feed, "a", Some("https://img.example/a.jpg")).await;
    let id = s.create_batch(None).await.unwrap().batch_id.unwrap();
    let mut input = common::digest("Politik", "Schlagzeile <i>x</i>", &[a]);
    input.title = Some("Der Tag".into());
    s.ack_batch(&id, Some(&input), "mcp").await.unwrap();

    let state = AppState::new(t.db.clone(), t.cfg.clone()).unwrap();
    let app = oxwire::web::router(state, CancellationToken::new());
    let get = |path: &str| {
        Request::builder()
            .uri(path)
            .header("sec-fetch-site", "same-origin")
            .body(Body::empty())
            .unwrap()
    };
    let r = app.clone().oneshot(get("/digests/1")).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let html = String::from_utf8(
        axum::body::to_bytes(r.into_body(), 1 << 22)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("<h1>Der Tag</h1>"));
    assert!(html.contains("digest-card lead"));
    assert!(html.contains("src=\"https://img.example/a.jpg\""));
    assert!(html.contains(&format!("href=\"/articles/{a}\"")));
    assert!(
        html.contains("Schlagzeile &#60;i&#62;x&#60;/i&#62;")
            || html.contains("Schlagzeile &lt;i&gt;")
    );
    assert!(html.contains("href=\"https://news.example/a\""));

    let r = app.oneshot(get("/digests")).await.unwrap();
    let html = String::from_utf8(
        axum::body::to_bytes(r.into_body(), 1 << 22)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("Der Tag"));
    assert!(html.contains("https://img.example/a.jpg"));
}

#[tokio::test]
async fn assistant_gets_preferences_and_recent_stories() {
    use rmcp::{Json, handler::server::wrapper::Parameters};
    let t = common::setup().await;
    let s = DigestService::new(t.db.clone(), t.cfg.clone());
    let mcp = oxwire::mcp::OxwireMcp::new(s.clone());

    // Preferences are saved from the settings page.
    let state = AppState::new(t.db.clone(), t.cfg.clone()).unwrap();
    let app = oxwire::web::router(state, CancellationToken::new());
    let r = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/settings")
                .header("sec-fetch-site", "same-origin")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(
                    "digest_preferences=++Mehr+Lokales%0D%0Akein+Sport++&skip_read=1",
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(r.status().is_redirection());
    let Json(topics) = mcp.get_topics().await.unwrap();
    assert_eq!(
        topics.preferences.as_deref(),
        Some("Mehr Lokales\nkein Sport")
    );

    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    common::add_articles(&t.db, feed, "x", 1).await;
    let id = s.create_batch(None).await.unwrap().batch_id.unwrap();
    let mut input = common::digest("Politik", "Haushalt beschlossen", &[]);
    input.title = Some("Der Tag".into());
    s.ack_batch(&id, Some(&input), "mcp").await.unwrap();

    common::add_articles(&t.db, feed, "y", 1).await;
    let Json(p) = mcp
        .get_pending_articles(Parameters(oxwire::mcp::GetPendingParams {
            limit: None,
            ignore_minimum: false,
        }))
        .await
        .unwrap();
    assert_eq!(p.preferences.as_deref(), Some("Mehr Lokales\nkein Sport"));
    assert_eq!(p.recent_digests.len(), 1);
    assert_eq!(p.recent_digests[0].title, "Der Tag");
    assert_eq!(p.recent_digests[0].sections[0].topic, "Politik");
    assert_eq!(
        p.recent_digests[0].sections[0].headlines,
        ["Haushalt beschlossen"]
    );

    // Clearing the field removes the preferences.
    db::settings::set_text(&t.db, db::settings::DIGEST_PREFERENCES, "  ")
        .await
        .unwrap();
    assert!(mcp.get_topics().await.unwrap().0.preferences.is_none());
}

#[tokio::test]
async fn catch_all_topic_can_be_renamed() {
    let t = common::setup().await;
    let s = DigestService::new(t.db.clone(), t.cfg.clone());
    db::topics::create(&t.db, "Politik", "", 0).await.unwrap();
    assert_eq!(db::topics::fallback_name(&t.db).await.unwrap(), "Other");

    let state = AppState::new(t.db.clone(), t.cfg.clone()).unwrap();
    let app = oxwire::web::router(state, CancellationToken::new());
    let post = |path: &str, body: &str| {
        Request::builder()
            .method("POST")
            .uri(path)
            .header("sec-fetch-site", "same-origin")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let location =
        |r: &axum::response::Response| r.headers()["location"].to_str().unwrap().to_string();
    // Renaming to an existing topic is refused.
    let r = app
        .clone()
        .oneshot(post("/topics/fallback", "name=politik"))
        .await
        .unwrap();
    assert!(location(&r).contains("err="), "{}", location(&r));
    let r = app
        .clone()
        .oneshot(post("/topics/fallback", "name=+Sonstiges+"))
        .await
        .unwrap();
    assert!(location(&r).contains("ok="), "{}", location(&r));
    assert_eq!(db::topics::fallback_name(&t.db).await.unwrap(), "Sonstiges");
    // A topic with the catch-all name cannot be created.
    let r = app
        .clone()
        .oneshot(post("/topics", "name=sonstiges"))
        .await
        .unwrap();
    assert!(location(&r).contains("err="), "{}", location(&r));

    // The digest puts the renamed catch-all topic last.
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    common::add_articles(&t.db, feed, "x", 1).await;
    let id = s.create_batch(None).await.unwrap().batch_id.unwrap();
    let input = DigestInput {
        sections: vec![
            section("sonstiges", vec![item("Rest", &[])]),
            section("Politik", vec![item("Wahl", &[])]),
        ],
        ..Default::default()
    };
    s.ack_batch(&id, Some(&input), "mcp").await.unwrap();
    let doc = db::digests::get(&t.db, 1)
        .await
        .unwrap()
        .unwrap()
        .doc()
        .unwrap();
    let topics: Vec<&str> = doc.sections.iter().map(|s| s.topic.as_str()).collect();
    assert_eq!(topics, ["Politik", "Sonstiges"]);
}

#[tokio::test]
async fn existing_installations_keep_their_catch_all_name() {
    let t = common::setup().await;
    let migration = include_str!("../migrations/0007_fallback_topic.sql");
    // Fresh database: nothing stored, the default applies.
    sqlx::raw_sql(migration).execute(&t.db).await.unwrap();
    assert_eq!(db::topics::fallback_name(&t.db).await.unwrap(), "Other");
    // A database with data keeps the old name.
    common::add_feed(&t.db, "https://news.example/feed").await;
    sqlx::raw_sql(migration).execute(&t.db).await.unwrap();
    assert_eq!(db::topics::fallback_name(&t.db).await.unwrap(), "Sonstiges");
}

async fn add_text(db: &db::Db, id: i64, html: &str) {
    sqlx::query("UPDATE articles SET content_html = ? WHERE id = ?")
        .bind(html)
        .bind(id)
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn assistant_gets_the_article_text() {
    let t = common::setup().await;
    let s = DigestService::new(t.db.clone(), t.cfg.clone());
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let ids = common::add_articles(&t.db, feed, "x", 3).await;
    add_text(
        &t.db,
        ids[0],
        &format!(
            "<p>Der Preis: 49&nbsp;€.</p><p>{}</p>",
            "wort ".repeat(3000)
        ),
    )
    .await;
    add_text(&t.db, ids[1], "<p>Teaser x 1</p>").await;

    let b = s.create_batch(None).await.unwrap();
    let text = b.articles[0].text.as_deref().unwrap();
    assert!(text.starts_with("Der Preis: 49 €. wort"), "{text}");
    let n = text.chars().count();
    assert!((3900..=4000).contains(&n), "{n}");
    assert_eq!(b.articles[1].text, None, "says no more than the teaser");
    assert_eq!(b.articles[2].text, None);

    // A large batch shares the budget.
    for id in common::add_articles(&t.db, feed, "y", 57).await {
        add_text(&t.db, id, &"wort ".repeat(3000)).await;
    }
    let b = s.create_batch(None).await.unwrap();
    let total: usize = b
        .articles
        .iter()
        .filter_map(|a| a.text.as_ref())
        .map(|t| t.chars().count())
        .sum();
    assert!((50_000..=60_000).contains(&total), "{total}");

    db::settings::set(&t.db, "article_chars", 0).await.unwrap();
    let b = s.create_batch(None).await.unwrap();
    assert!(b.articles.iter().all(|a| a.text.is_none()));
}

/// Two published stories (Politik, Technik) that are unread.
async fn unread_digest(t: &common::TestDb, s: &DigestService, feed: i64) -> (i64, i64) {
    db::topics::create(&t.db, "Politik", "", 0).await.unwrap();
    db::topics::create(&t.db, "Technik", "", 1).await.unwrap();
    let a = add_article(&t.db, feed, "a", Some("https://img.example/a.jpg")).await;
    let b = add_article(&t.db, feed, "b", Some("https://img.example/b.jpg")).await;
    let id = s.create_batch(None).await.unwrap().batch_id.unwrap();
    let input = DigestInput {
        sections: vec![
            section("Politik", vec![item("Wahl", &[a])]),
            section("Technik", vec![item("Handy", &[b])]),
        ],
        ..Default::default()
    };
    s.ack_batch(&id, Some(&input), "mcp").await.unwrap();
    (a, b)
}

async fn is_unread(t: &common::TestDb, id: i64) -> bool {
    let mut c = t.db.acquire().await.unwrap();
    db::digests::is_unread(&mut c, id).await.unwrap()
}

#[tokio::test]
async fn unread_digest_is_merged_into_the_next_one() {
    let t = common::setup().await;
    let s = DigestService::new(t.db.clone(), t.cfg.clone());
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let (a, b) = unread_digest(&t, &s, feed).await;
    let c = add_article(&t.db, feed, "c", None).await;

    // Off by default.
    assert!(s.create_batch(None).await.unwrap().unread_digest.is_none());

    db::settings::set(&t.db, "merge_unread", 1).await.unwrap();
    let batch = s.create_batch(None).await.unwrap();
    let old = batch.unread_digest.unwrap();
    let heads: Vec<(i64, &str)> = old
        .stories
        .iter()
        .map(|s| (s.id, s.headline.as_str()))
        .collect();
    assert_eq!(heads, [(1, "Wahl"), (2, "Handy")]);
    assert!(s.recent_digests(Some(old.id)).await.unwrap().is_empty());
    assert!(is_unread(&t, 1).await, "nothing changes before the ack");

    let mut update = item("Wahl entschieden", &[c]);
    update.from_previous = vec![1, 77];
    let input = DigestInput {
        sections: vec![section("Politik", vec![update])],
        ..Default::default()
    };
    s.ack_batch(&batch.batch_id.unwrap(), Some(&input), "mcp")
        .await
        .unwrap();
    assert!(!is_unread(&t, 1).await);
    assert!(is_unread(&t, 2).await);

    let doc = db::digests::get(&t.db, 2)
        .await
        .unwrap()
        .unwrap()
        .doc()
        .unwrap();
    assert_eq!(doc.sections.len(), 2);
    let wahl = &doc.sections[0].items;
    assert_eq!(wahl.len(), 1);
    assert_eq!(wahl[0].headline, "Wahl entschieden");
    let ids: Vec<i64> = wahl[0].sources.iter().map(|s| s.article_id).collect();
    assert_eq!(ids, [c, a]);
    assert_eq!(wahl[0].image.as_deref(), Some("https://img.example/a.jpg"));
    // Not mentioned by the assistant: taken over unchanged.
    let handy = &doc.sections[1].items[0];
    assert_eq!(handy.text, "Text zu Handy.");
    assert_eq!(handy.sources[0].article_id, b);
    assert_eq!(handy.image.as_deref(), Some("https://img.example/b.jpg"));

    // Still unread at the next run: the stories move on.
    add_article(&t.db, feed, "d", None).await;
    let batch = s.create_batch(None).await.unwrap();
    assert_eq!(batch.unread_digest.unwrap().stories.len(), 2);

    // No digest for the batch: the old one stays unread.
    s.ack_batch(&batch.batch_id.unwrap(), None, "mcp")
        .await
        .unwrap();
    assert!(is_unread(&t, 2).await);
}

#[tokio::test]
async fn read_digests_and_old_stories_are_not_merged() {
    let t = common::setup().await;
    let s = DigestService::new(t.db.clone(), t.cfg.clone());
    db::settings::set(&t.db, "merge_unread", 1).await.unwrap();
    let feed = common::add_feed(&t.db, "https://news.example/feed").await;
    let (a, _) = unread_digest(&t, &s, feed).await;
    sqlx::query("UPDATE articles SET first_seen_at = first_seen_at - 4 * 86400 WHERE id = ?")
        .bind(a)
        .execute(&t.db)
        .await
        .unwrap();
    let c = add_article(&t.db, feed, "c", None).await;
    let batch = s.create_batch(None).await.unwrap();
    let old = batch.unread_digest.unwrap();
    assert_eq!(old.stories.len(), 1);
    assert_eq!(
        (old.stories[0].id, old.stories[0].topic.as_str()),
        (2, "Technik")
    );

    // Opened in the web UI while the digest is being written: read, so
    // nothing is taken over any more.
    let state = AppState::new(t.db.clone(), t.cfg.clone()).unwrap();
    let app = oxwire::web::router(state, CancellationToken::new());
    let r = app
        .oneshot(
            Request::builder()
                .uri("/digests/1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert!(!is_unread(&t, 1).await);
    s.ack_batch(
        &batch.batch_id.unwrap(),
        Some(&common::digest("Politik", "Neu", &[c])),
        "mcp",
    )
    .await
    .unwrap();
    let doc = db::digests::get(&t.db, 2)
        .await
        .unwrap()
        .unwrap()
        .doc()
        .unwrap();
    assert_eq!(doc.sections.iter().map(|s| s.items.len()).sum::<usize>(), 1);

    db::digests::mark_read(&t.db, 2).await.unwrap();
    add_article(&t.db, feed, "d", None).await;
    assert!(s.create_batch(None).await.unwrap().unread_digest.is_none());
}
