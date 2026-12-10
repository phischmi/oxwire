//! Recurring blocks (ads, "follow us" bars) are found per feed and removed.

mod common;

use oxwire::{boilerplate, db, poller};

const AD: &str = r#"<div style="background-color:#fff8e6"><strong>Dir gefällt, was wir machen?</strong> Dann hilft uns ein Einkauf über unseren Amazon-Link. Für dich wird nichts teurer.<br /><a href="https://link.amazon/abc">Amazon.de öffnen und wie gewohnt einkaufen →</a></div>"#;
const FOLLOW: &str = r#"<div><strong>Wo du uns folgen kannst:</strong> <a href="https://x.example/blog">X</a><a href="https://bsky.example/blog">Bluesky</a></div>"#;

const STORIES: &[(&str, &str)] = &[
    (
        "Neue Kamera vorgestellt",
        "Der Hersteller zeigt ein kompaktes Modell mit großem Sensor.",
    ),
    (
        "Router bekommt Update",
        "Die Firmware schließt mehrere Lücken und bringt Mesh-Funktionen.",
    ),
    (
        "Streamingdienst erhöht Preise",
        "Das Standard-Abo kostet künftig einen Euro mehr im Monat.",
    ),
    (
        "Smartwatch misst Blutdruck",
        "Die Funktion soll zunächst in Europa freigeschaltet werden.",
    ),
    (
        "Browser blockiert Tracker",
        "Drittanbieter-Cookies werden ab der nächsten Version gesperrt.",
    ),
    (
        "Konsole wird kleiner",
        "Die überarbeitete Version spart Strom und Platz unter dem TV.",
    ),
    (
        "E-Auto lädt schneller",
        "Eine neue Ladesoftware verkürzt die Standzeit am Schnelllader.",
    ),
    (
        "Messenger mit neuen Kanälen",
        "Gruppen lassen sich jetzt in Themen-Kanäle aufteilen.",
    ),
];

fn item(i: usize) -> String {
    let (title, teaser) = STORIES[i];
    format!(
        r#"<item><title>{title}</title><link>https://blog.example/{i}</link><guid>https://blog.example/?p={i}</guid>
<description><![CDATA[<div><img src="https://blog.example/img/{i}.webp" /></div>{teaser}<p><p><strong>Zum Beitrag:</strong> <a href="https://blog.example/{i}">{title}</a></p> {AD} {FOLLOW}]]></description></item>"#
    )
}

fn feed(items: std::ops::Range<usize>) -> Vec<u8> {
    let body: String = items.map(item).collect();
    format!(r#"<?xml version="1.0"?><rss version="2.0"><channel><title>Blog</title>{body}</channel></rss>"#)
        .into_bytes()
}

async fn store(db: &db::Db, feed_id: i64, items: std::ops::Range<usize>) -> usize {
    let f = db::feeds::get(db, feed_id).await.unwrap().unwrap();
    let parsed =
        poller::parse::parse_feed(&feed(items), "https://blog.example/feed/", db::now()).unwrap();
    poller::store_entries(db, &f, &parsed.entries, 365, db::now())
        .await
        .unwrap()
}

#[derive(sqlx::FromRow, Debug)]
struct Row {
    title: String,
    summary: String,
    content_html: Option<String>,
    boilerplate_html: Option<String>,
    filtered_by: Option<i64>,
}

async fn rows(db: &db::Db, feed_id: i64) -> Vec<Row> {
    sqlx::query_as(
        "SELECT title, summary, content_html, boilerplate_html, filtered_by FROM articles
         WHERE feed_id = ? ORDER BY id",
    )
    .bind(feed_id)
    .fetch_all(db)
    .await
    .unwrap()
}

fn assert_clean(r: &Row) {
    let html = r.content_html.as_deref().unwrap();
    assert!(!html.contains("Amazon"), "{}: {html}", r.title);
    assert!(!html.contains("folgen"), "{}: {html}", r.title);
    assert!(html.contains("Zum Beitrag"), "{}: {html}", r.title);
    assert!(html.contains(".webp"), "{}: {html}", r.title);
    assert!(!r.summary.contains("Amazon"), "{}: {}", r.title, r.summary);
    assert!(!r.summary.contains("folgen"), "{}: {}", r.title, r.summary);
    assert!(
        r.summary.contains("Zum Beitrag"),
        "{}: {}",
        r.title,
        r.summary
    );
    let removed = r.boilerplate_html.as_deref().unwrap_or_default();
    assert!(
        removed.contains("Amazon") && removed.contains("folgen"),
        "{}",
        r.title
    );
}

#[tokio::test]
async fn first_import_removes_recurring_boxes_before_filters() {
    let t = common::setup().await;
    let feed_id = common::add_feed(&t.db, "https://blog.example/feed/").await;
    // Would remove every entry if it saw the ad box.
    db::filters::create(&t.db, Some(feed_id), "block", "text", "amazon")
        .await
        .unwrap();
    assert_eq!(store(&t.db, feed_id, 0..6).await, 6);
    for r in rows(&t.db, feed_id).await {
        assert_clean(&r);
        assert_eq!(r.filtered_by, None, "{}", r.title);
    }
    assert_eq!(
        db::feeds::boilerplate_count(&t.db, feed_id).await.unwrap(),
        2
    );
}

#[tokio::test]
async fn earlier_articles_are_cleaned_once_blocks_recur() {
    let t = common::setup().await;
    let feed_id = common::add_feed(&t.db, "https://blog.example/feed/").await;
    // Two articles are not enough to call anything recurring.
    assert_eq!(store(&t.db, feed_id, 0..2).await, 2);
    for r in rows(&t.db, feed_id).await {
        assert!(r.content_html.unwrap().contains("Amazon"));
        assert!(r.boilerplate_html.is_none());
    }
    // A third one is: all three are cleaned.
    assert_eq!(store(&t.db, feed_id, 0..3).await, 1);
    let all = rows(&t.db, feed_id).await;
    assert_eq!(all.len(), 3);
    all.iter().for_each(assert_clean);
}

#[tokio::test]
async fn switched_off_feed_keeps_everything() {
    let t = common::setup().await;
    let feed_id = common::add_feed(&t.db, "https://blog.example/feed/").await;
    db::feeds::set_strip_boilerplate(&t.db, feed_id, false)
        .await
        .unwrap();
    store(&t.db, feed_id, 0..6).await;
    for r in rows(&t.db, feed_id).await {
        assert!(r.content_html.unwrap().contains("Amazon"));
        assert!(r.summary.contains("Amazon"));
        assert!(r.boilerplate_html.is_none());
    }
    // Switching it on cleans the stored articles.
    db::feeds::set_strip_boilerplate(&t.db, feed_id, true)
        .await
        .unwrap();
    let mut tx = db::begin_write(&t.db).await.unwrap();
    boilerplate::refresh_feed(&mut tx, feed_id).await.unwrap();
    tx.commit().await.unwrap();
    rows(&t.db, feed_id).await.iter().for_each(assert_clean);
}

#[tokio::test]
async fn articles_from_before_the_feature_are_backfilled() {
    let t = common::setup().await;
    let feed_id = common::add_feed(&t.db, "https://blog.example/feed/").await;
    store(&t.db, feed_id, 0..5).await;
    // Pretend they were stored by an older version.
    for (i, (title, teaser)) in STORIES.iter().enumerate().take(5) {
        let html = format!(
            "<div><img src=\"https://blog.example/img/{i}.webp\"></div>{}<p><strong>Zum Beitrag:</strong> {}</p>{AD}{FOLLOW}",
            teaser, title
        );
        sqlx::query(
            "UPDATE articles SET content_html = ?, summary = ?, block_hashes = NULL,
                 boilerplate_html = NULL
             WHERE feed_id = ? AND url = ?",
        )
        .bind(&html)
        .bind(oxwire::text::html_to_text(&html))
        .bind(feed_id)
        .bind(format!("https://blog.example/{i}"))
        .execute(&t.db)
        .await
        .unwrap();
    }
    sqlx::query("UPDATE feeds SET boilerplate_hashes = NULL")
        .execute(&t.db)
        .await
        .unwrap();
    assert_eq!(boilerplate::backfill(&t.db).await.unwrap(), 5);
    assert_eq!(boilerplate::backfill(&t.db).await.unwrap(), 0);
    rows(&t.db, feed_id).await.iter().for_each(assert_clean);
}

/// Manual check against a downloaded real feed:
/// `OXWIRE_FEED_FILE=feed.xml cargo test --test boilerplate real_feed -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn real_feed() {
    let path = std::env::var("OXWIRE_FEED_FILE").expect("OXWIRE_FEED_FILE");
    let body = std::fs::read(path).unwrap();
    let t = common::setup().await;
    let feed_id = common::add_feed(&t.db, "https://real.example/feed/").await;
    let f = db::feeds::get(&t.db, feed_id).await.unwrap().unwrap();
    let parsed = poller::parse::parse_feed(&body, "https://real.example/feed/", db::now()).unwrap();
    poller::store_entries(&t.db, &f, &parsed.entries, 365, db::now())
        .await
        .unwrap();
    for r in rows(&t.db, feed_id).await.iter().take(3) {
        println!(
            "=== {}\n--- summary: {}\n--- removed: {}\n",
            r.title,
            r.summary,
            oxwire::text::html_to_text(r.boilerplate_html.as_deref().unwrap_or(""))
        );
    }
}
