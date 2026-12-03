mod common;

use oxwire::{db, opml};

const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<opml version="1.0">
  <head><title>Export aus Reader</title></head>
  <body>
    <outline text="Tech" title="Tech">
      <outline type="rss" text="heise online" title="heise online" xmlUrl="https://www.heise.de/rss/heise-atom.xml" htmlUrl="https://www.heise.de/"/>
      <outline text="Unterordner">
        <outline type="rss" text="Golem &amp; Co" xmlUrl="https://rss.golem.de/rss.php?feed=ATOM1.0"/>
      </outline>
    </outline>
    <outline text="Politik">
      <outline type="rss" text="Tagesschau" xmlUrl="https://www.tagesschau.de/xml/rss2/"/>
    </outline>
    <outline type="rss" text="Ohne Ordner" xmlUrl="https://blog.example.org/feed" category="/Wissenschaft"/>
    <outline type="rss" text="Kaputt" xmlUrl="javascript:alert(1)"/>
    <outline type="rss" text="Doppelt" xmlUrl="https://www.heise.de/rss/heise-atom.xml"/>
  </body>
</opml>"#;

#[test]
fn parses_nested_folders_and_categories() {
    let feeds = opml::parse(SAMPLE).unwrap();
    assert_eq!(feeds.len(), 6);
    assert_eq!(feeds[0].title.as_deref(), Some("heise online"));
    assert_eq!(feeds[0].category.as_deref(), Some("Tech"));
    assert_eq!(feeds[0].site_url.as_deref(), Some("https://www.heise.de/"));
    assert_eq!(feeds[1].title.as_deref(), Some("Golem & Co"));
    assert_eq!(
        feeds[1].category.as_deref(),
        Some("Unterordner"),
        "innermost folder wins"
    );
    assert_eq!(feeds[2].category.as_deref(), Some("Politik"));
    assert_eq!(
        feeds[3].category.as_deref(),
        Some("Wissenschaft"),
        "category attribute"
    );
}

#[test]
fn rejects_non_opml() {
    assert!(opml::parse("<html><body>nope</body></html>").is_err());
    assert!(opml::parse("<<<").is_err());
}

#[tokio::test]
async fn import_maps_topics_and_skips_duplicates() {
    let t = common::setup().await;
    let politik = db::topics::create(&t.db, "politik", "Politik", 0)
        .await
        .unwrap();
    // Pre-existing feed counts as "existing".
    common::add_feed(&t.db, "https://www.tagesschau.de/xml/rss2/").await;

    let r = opml::import(&t.db, SAMPLE, false).await.unwrap();
    assert_eq!(r.added, 3, "{r:?}");
    assert_eq!(r.existing, 2, "{r:?}");
    assert_eq!(r.invalid, 1, "{r:?}");
    assert_eq!(r.topics_created, 0);

    let heise = db::feeds::find_by_url(&t.db, "https://www.heise.de/rss/heise-atom.xml")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(heise.custom_title.as_deref(), Some("heise online"));
    assert!(
        heise.default_topic_id.is_none(),
        "topic 'Tech' does not exist and is not created"
    );

    // Second import is a no-op.
    let r = opml::import(&t.db, SAMPLE, true).await.unwrap();
    assert_eq!(r.added, 0);
    assert_eq!(r.existing, 5);

    // Fresh DB with create_topics.
    let t2 = common::setup().await;
    let r = opml::import(&t2.db, SAMPLE, true).await.unwrap();
    assert_eq!(r.added, 4);
    assert_eq!(
        r.topics_created, 4,
        "Tech, Unterordner, Politik, Wissenschaft"
    );
    assert_eq!(r.with_topic, 4);
    let _ = politik;
}

#[tokio::test]
async fn export_roundtrip() {
    let t = common::setup().await;
    let tech = db::topics::create(&t.db, "Tech & IT", "", 0).await.unwrap();
    db::feeds::create(
        &t.db,
        &db::feeds::NewFeed {
            url: "https://a.example/feed?x=1&y=2".into(),
            custom_title: Some("A \"quoted\" <feed>".into()),
            default_topic_id: Some(tech),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    common::add_feed(&t.db, "https://b.example/rss").await;

    let xml = opml::export(&t.db).await.unwrap();
    let parsed = opml::parse(&xml).unwrap();
    assert_eq!(parsed.len(), 2);
    let a = parsed
        .iter()
        .find(|f| f.url.starts_with("https://a.example"))
        .unwrap();
    assert_eq!(a.url, "https://a.example/feed?x=1&y=2");
    assert_eq!(a.title.as_deref(), Some("A \"quoted\" <feed>"));
    assert_eq!(a.category.as_deref(), Some("Tech & IT"));
    let b = parsed
        .iter()
        .find(|f| f.url.starts_with("https://b.example"))
        .unwrap();
    assert_eq!(b.category, None);
}
