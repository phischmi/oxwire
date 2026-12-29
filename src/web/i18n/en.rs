//! English texts.

use super::tr::*;

pub static TR: Tr = Tr {
    // UI texts
    filter_rule: "Rule",
    choose_feed_title: "Choose a feed",
    subscribe: "Subscribe",
    feed_url_hint: "A website address is enough – oxwire finds the feed itself.",
    shortcuts_hint: "Tip: press ? for all keyboard shortcuts (j/k to move, m read, s star).",
    filters_title: "Filter rules",
    filters_intro: "Filtered articles never reach a digest and count as read, also in reader apps. Separate keywords with commas; they match whole words, ignoring case. A * at the start or end allows longer words (football* also matches “footballer”).",
    no_filters: "No filter rules yet.",
    filter_block: "Hide if",
    filter_keep: "Keep only if",
    filter_field_title: "title",
    filter_field_text: "title or teaser",
    filter_field_url: "link address",
    filter_contains: "contains",
    filter_terms_placeholder: "advertisement, giveaway, football*",
    filter_terms: "Keywords",
    filter_scope: "Applies to",
    filter_hits: "Hits",
    filter_all_feeds: "All feeds",
    filter_apply_existing: "Also apply to existing pending and unread articles",
    add_filter: "Add rule",
    filter_keep_hint: "“Keep only” works per feed: if a feed has such rules, only articles matching at least one of them stay.",
    login_title: "Sign in",
    login_button: "Sign in",
    setup_title: "Set up oxwire",
    setup_intro: "Choose the password for the web interface. As a safeguard you need the setup code that oxwire writes to its log on startup.",
    setup_code: "Setup code",
    setup_code_hint: "Find it with: docker compose logs oxwire | grep setup",
    setup_button: "Set password",
    new_login_password: "New password",
    repeat_password: "Repeat password",
    current_password: "Current password",
    change_password: "Change password",
    login_section: "Sign-in",
    active_sessions: "Signed-in browsers",
    logout: "Sign out",
    logout_others: "Sign out all others",
    forgot_password_hint: "Forgot the password? Run “docker compose exec oxwire /oxwire reset-password” on the server, then set it up again.",
    login_proxy_hint: "Sign-in is handled by the reverse proxy (OXWIRE_UI_AUTH=proxy).",
    nav_dashboard: "Dashboard",
    nav_articles: "Read",
    nav_feeds: "Feeds",
    nav_topics: "Topics",
    nav_digests: "Archive",
    nav_stats: "Statistics",
    nav_settings: "Settings",
    switch_lang: "Auf Deutsch umschalten",
    toggle_theme: "Appearance",
    source_code: "Source code",
    footer_credit: "coded with ❤️ and 🤖",
    poll_all: "Fetch all feeds now",
    last_ack: "Last acknowledgement",
    last_ai_fetch: "Last fetch by the AI",
    pending_for_digest: "Pending for the digest",
    unread: "Unread",
    unread_lc: "unread",
    read_now: "Read now",
    failing_feeds: "Failing feeds",
    feed: "Feed",
    error: "Error",
    last_ok: "last OK",
    retry: "Retry",
    latest_unread: "New and unread",
    all: "All",
    no_unread: "All caught up.",
    last_digest: "Latest digest",
    read_digest: "Read full digest",
    no_digest_yet: "No digest yet. It shows up once the assistant hands it over with ack_batch.",
    export_opml: "Export OPML",
    add_feed: "Add feed",
    feed_url: "Feed or website address",
    name: "Name",
    optional: "optional",
    from_feed: "taken from the feed",
    default_topic: "Default topic",
    default_topic_hint_short: "only a hint for the AI",
    default_topic_hint: "Only a hint – the AI assigns every article individually.",
    none_option: "– none –",
    add_and_fetch: "Add and fetch",
    no_feeds: "No feeds yet. Add one above or import an OPML file.",
    status: "Status",
    unread_total: "Unread / total",
    import_opml: "Import OPML",
    opml_file: "OPML file",
    or_paste_opml: "… or paste OPML text",
    create_topics_from_folders: "Create missing topics from OPML folders",
    opml_import_hint: "Folder names that match an existing topic become the default topic. Feeds that already exist are skipped.",
    import: "Import",
    disabled: "disabled",
    fetched: "fetched",
    fetch_now: "Fetch now",
    edit: "Edit",
    delete: "Delete",
    back: "Back",
    custom_name: "Custom name",
    feed_active: "Feed active (gets fetched)",
    save: "Save",
    stored: "stored",
    pending_lc: "pending for the digest",
    website: "Website",
    latest_of_feed: "Latest articles of this feed",
    no_articles_yet: "No articles yet.",
    delete_feed: "Delete feed",
    delete_feed_hint: "Deletes the feed and all its stored articles.",
    topics_intro: "The fixed list of topics for your digest. The description helps the AI assign articles, so be specific (e.g. “national and state politics, elections, legislation; no economic policy”). The order defines the structure.",
    new_topic: "New topic",
    order: "Order",
    description: "Description",
    topic_desc_placeholder: "What belongs to this topic, and what doesn't?",
    create: "Create",
    read_topic: "Read articles",
    always_present: "always present",
    fallback_description: "Catch-all topic for everything that does not clearly fit any other topic. It always comes last in the digest. The name is passed to the AI as is and can be changed.",
    starred: "Starred",
    filter_search: "Filter and search",
    search: "Search",
    search_placeholder: "Full text in title and teaser",
    all_feeds: "all feeds",
    all_topics: "all topics",
    digest_status: "Digest status",
    any: "any",
    status_open: "pending",
    status_acked: "acknowledged",
    apply: "Apply",
    reset: "Reset",
    search_ignores_filters: "Search ignores the feed, topic and status filters.",
    mark_all_read: "Mark all as read",
    mark_all_read_confirm: "Mark all unread articles shown as read?",
    all_read: "All caught up. 🎉",
    no_articles_found: "No articles found.",
    older: "Older",
    newer: "Newer",
    badge_read: "read",
    badge_open: "pending",
    badge_open_hint: "Goes into the next digest",
    badge_acked_hint: "Already covered by a digest or acknowledged",
    mark_read: "Mark read",
    mark_unread: "Mark unread",
    star: "Star",
    unstar: "Unstar",
    original: "Original",
    back_to_list: "Back to list",
    next_unread: "Next unread",
    open_original: "Open original",
    digest_archive: "Digest archive",
    atom_feed: "Atom feed",
    no_digests: "No digests archived yet. They show up here once the assistant hands one over with ack_batch.",
    articles_lc: "articles",
    source: "source",
    delete_digest: "Delete digest",
    delete_digest_confirm: "Delete this digest from the archive?",
    consent_failed: "Cannot connect",
    consent_retry: "Start the connection again in the client (e.g. claude.ai → connector).",
    consent_title: "Allow access?",
    consent_wants: "wants to access your oxwire MCP server.",
    consent_scope: "The client can then read pending articles, acknowledge batches, archive digests and search articles. It cannot change feeds or settings.",
    consent_redirect: "Redirects to",
    allow: "Allow",
    deny: "Deny",
    consent_revoke_hint: "You can disconnect clients at any time under",
    fetch_and_digest: "Fetching & digest",
    skip_read_label: "Leave read articles out of the digest",
    skip_read_hint: "Anything you already read here or in a reader app is not handed to the AI. Marking it unread again brings it back, as long as it has not been acknowledged yet.",
    read_on_ack_label: "Mark articles as read after the digest",
    read_on_ack_hint: "Once the AI acknowledges a batch, its articles count as read – in reader apps too. Turn it off to keep them unread and read them yourself.",
    merge_unread_label: "Merge an unread digest into the next one",
    merge_unread_hint: "If you have not read the last digest when the next one is written, its stories move into the new one, updated where there is news, and the old digest is marked as read. Stories older than three days are left out.",
    preferences_label: "Digest preferences",
    preferences_hint: "What the AI should keep in mind for every digest: what interests you most, what can be shorter or left out, tone and length. Applies from the next run.",
    preferences_placeholder: "e.g. local politics in detail, sports only for major events, no celebrity news.",
    page_images_label: "Take missing preview images from the article page",
    page_images_hint: "If a feed ships no picture, oxwire uses the article page's preview image (og:image). Applies to new articles (last 3 days). A picture that a site shows on every page (such as its logo) is not used.",
    full_text_label: "Load full articles",
    full_text_hint: "If a feed only ships a teaser, oxwire fetches the article page and keeps the actual text – like the reader view in your browser. Applies to new articles (last 3 days) in the web UI and in reader apps. Paywalled pages, cookie walls and JavaScript-only pages keep the teaser. Individual feeds can override this.",
    feed_full_text: "Full articles",
    full_text_default: "As in settings",
    full_text_on: "On",
    full_text_off: "Off",
    feed_full_text_hint: "Fetches the article page for feeds that only ship a teaser. Applies to new articles.",
    feed_boilerplate: "Remove recurring blocks",
    feed_boilerplate_hint: "Removes boxes the feed adds to many entries, such as ads, donation appeals or \"follow us\" bars. oxwire spots them by itself once they repeat across several articles, and then cleans earlier articles too.",
    feed_boilerplate_found: "Currently recognised",
    boilerplate_removed: "Removed recurring blocks",
    load_full_article: "Load full article",
    full_article_loaded: "Full article from the website",
    full_article_badge: "Full text",
    default_value: "Default",
    empty_is_default: "leave empty for default",
    reader_apps: "Reader apps (Google Reader API)",
    reader_apps_intro: "Apps like Capy Reader, Reeder, NetNewsWire, FeedMe or ReadYou can use oxwire as their sync server. Read and starred state then end up here and vice versa. Choose “FreshRSS” or “Google Reader API” as the account type.",
    server_url: "Server URL",
    username: "Username",
    password: "Password",
    password_shown_once: "Shown only now. Enter it in the app; a new password signs out all apps.",
    password_set: "set",
    password_not_set: "not set – interface off",
    signed_in_apps: "Signed-in apps",
    new_password: "Generate new password",
    enable_reader_api: "Enable and generate password",
    disable_reader_api: "Disable",
    reader_apps_hint: "If your reverse proxy adds its own authentication, /accounts/ClientLogin and /reader/api/0/ must bypass it (see docker-compose.yml).",
    mcp_connector: "MCP connector",
    mcp_url_intro: "Server URL for claude.ai (Settings → Connectors → Add custom connector):",
    mcp_auth_hint: "Authentication via OAuth: when connecting, oxwire's consent page opens. Sign in there and approve the access.",
    mcp_static_token_active: "A static token (OXWIRE_MCP_TOKEN) is active as well.",
    connected_clients: "Connected clients",
    no_clients: "No client connected yet.",
    connected_since: "Connected since",
    last_active: "Last active",
    disconnect: "Disconnect",
    atom_title: "Atom feed of digests",
    atom_intro: "Subscribe to your archived digests in a feed reader:",
    atom_secret_hint: "The URL contains a secret – do not share it. Change it via OXWIRE_DIGEST_FEED_TOKEN.",
    atom_disabled: "Disabled. Set OXWIRE_DIGEST_FEED_TOKEN (at least 16 characters) to enable it.",
    language: "Language",
    language_hint: "Applies to the web interface in this browser. The digest language is set by your prompt.",
    appearance: "Appearance",
    appearance_hint: "“System” follows your device's light/dark setting and changes with it. Applies to this browser; the button at the top right cycles through the modes too.",
    api_digest: "Digest via API",
    api_digest_intro: "oxwire writes the digests itself at fixed times, through the Claude API or an OpenAI-compatible API (OpenAI, Ollama, LM Studio, …). Neither the Claude app nor a scheduled task is needed. The MCP connector keeps working.",
    api_key_missing: "No API set up. For Claude: create a key in the Claude Console and add it to .env as OXWIRE_ANTHROPIC_API_KEY (billed per token, separately from a Claude subscription). For OpenAI: OXWIRE_OPENAI_API_KEY. For a local server such as Ollama: OXWIRE_OPENAI_BASE_URL, e.g. http://ollama:11434/v1. Then recreate the container (docker compose up -d).",
    api_enabled_label: "Create digests at these times",
    api_times_label: "Times",
    api_times_hint: "For example 07:00, 18:00. If no articles are pending, the run is skipped and costs nothing.",
    api_model_label: "Model",
    api_model_hint: "Cost per digest, roughly estimated for 150 articles with teasers at list prices. Considerably more with full text.",
    api_lang_label: "Digest language",
    api_run_now: "Create now",
    feedback_more: "More like this",
    feedback_less: "Less like this",
    feedback_title: "Your feedback",
    feedback_intro: "Use the thumbs below each story in a digest to say what you want to read more or less of. The model gets the latest ratings (60 days) as examples for the next digest.",
    feedback_empty: "No feedback yet. You find the thumbs below each story in a digest.",
    push_title: "Push notifications",
    push_intro: "Get notified as soon as a new digest is ready. Turn it on per device: in the browser or in the installed app.",
    push_enable: "Turn on for this device",
    push_disable: "Turn off for this device",
    push_active_here: "This device gets notifications.",
    push_unsupported: "This browser cannot receive push notifications. On iPhone and iPad (iOS 16.4 or later) it only works in the installed app: in Safari choose “Share → Add to Home Screen”, open oxwire from there and turn it on here.",
    push_denied: "Notifications are blocked for oxwire. Allow them in the site or app settings and reload the page.",
    push_needs_https: "Push notifications need HTTPS. Set OXWIRE_PUBLIC_URL to the https address you open oxwire with.",
    push_devices: "Devices",
    push_none: "No device yet.",
    push_test: "Send a test notification",
    push_remove: "Remove",
    api_running: "Running …",
    api_provider_label: "Provider",
    api_provider_claude: "Claude API",
    api_provider_openai: "OpenAI-compatible API",
    api_openai_model_hint: "The model name as the server knows it. oxwire shows tokens here, not cost. Server:",
    theme_system: "System",
    theme_light: "Light",
    theme_dark: "Dark",
    maintenance: "Maintenance",
    ack_all: "Acknowledge all pending",
    // Messages
    oauth_client_id_missing: "client_id is missing.",
    oauth_redirect_uri_missing: "redirect_uri is missing.",
    oauth_client_metadata: "Client metadata",
    oauth_unknown_client: "Unknown client. Please add the connector again.",
    oauth_redirect_uri_not_registered: "redirect_uri is not registered for this client.",
    oauth_unnamed_client: "Unnamed client",
    oauth_request_expired: "The request has expired. Please start the connection again.",
    login_passwords_differ: "The two passwords do not match.",
    login_password_too_long: "The password is too long.",
    login_wrong_password: "Wrong password.",
    login_setup_code_wrong: "The setup code is wrong. You find it in the container log.",
    login_current_password_wrong: "The current password is wrong.",
    login_password_changed: "Password changed. Other devices were signed out.",
    digests_digest_deleted: "Digest deleted.",
    dashboard_today: "today",
    dashboard_tomorrow: "tomorrow",
    dashboard_next_run: "next run",
    dashboard_off: "Off",
    dashboard_switch_on_in_settings: "switch it on in the settings",
    dashboard_no_run_yet: "No run yet",
    dashboard_running: "running",
    dashboard_nothing_pending: "nothing pending",
    dashboard_too_few: "too few articles",
    dashboard_failed: "failed",
    dashboard_estimated: "(estimated)",
    dashboard_this_month: "This month",
    number_thousands_sep: ",",
    dashboard_no_api_set_up: "No API set up.",
    dashboard_digest_already_running: "A digest run is already going on.",
    dashboard_digest_started: "Creating the digest. This usually takes a minute or two; reload the page afterwards.",
    dashboard_none_yet: "None yet",
    dashboard_never: "Never",
    dashboard_all_done: "nothing pending",
    dashboard_fetch_started: "Fetch started",
    dashboard_fetching_all_feeds: "Fetching all feeds.",
    feeds_keyword_missing: "Please enter at least one keyword.",
    feeds_filter_rule_added: "Filter rule added.",
    feeds_filter_rule_deleted: "Filter rule deleted.",
    feeds_url_missing: "Please enter a feed or website address (http or https).",
    feeds_feed_already_exists: "This feed already exists.",
    feeds_url_taken: "This URL already belongs to another feed.",
    feeds_feed_saved: "Feed saved.",
    feeds_feed_deleted: "Feed deleted.",
    feeds_no_opml_file_selected: "No OPML file selected.",
    feeds_invalid: "invalid",
    feeds_with_default_topic: "with default topic",
    feeds_topics_created: "topics created",
    common_invalid_url: "Invalid URL.",
    common_only_http: "Only http and https feeds are supported.",
    common_filtered: "filtered",
    common_auto_ack: "auto-ack",
    common_initial_import: "initial import",
    common_acknowledged_manually: "acknowledged manually",
    topics_name_empty: "The name must not be empty.",
    topics_name_too_long: "The name is too long (max. 60 characters).",
    topics_name_exists: "A topic with this name already exists.",
    topics_topic_created: "Topic created.",
    topics_topic_saved: "Topic saved.",
    topics_topic_deleted: "Topic deleted.",
    topics_catch_all_topic_renamed: "Catch-all topic renamed.",
    push_device_removed: "Device removed.",
    push_test_message: "Push notifications work. This is how oxwire tells you about new digests.",
    settings_unnamed: "Unnamed",
    settings_metadata_document: "metadata document",
    settings_registered: "registered",
    settings_none: "none",
    settings_time_missing: "Enter at least one time.",
    settings_model_missing: "Enter the model name, e.g. gpt-5-mini or llama3.3.",
    settings_settings_saved: "Settings saved.",
    settings_reader_disabled: "Reader interface disabled, all apps signed out.",
    settings_reader_user_invalid: "User name: 1–60 characters, no spaces.",
    settings_reader_password_generated: "New password generated. Apps signed in before have to sign in again.",
    settings_feedback_deleted: "Feedback deleted.",
    settings_client_revoked: "Client disconnected. Its tokens are invalid now.",
    articles_articles: "Articles",
    articles_full_article_loaded: "Full article loaded.",
    articles_fulltext_kept: "The web page has no matching text beyond the feed, e.g. because of a paywall, a cookie banner or because it only loads via JavaScript.",
    articles_could_not_load_article: "Could not load the article",
    // Settings fields
    setting_poll_interval_min_label: "Poll interval (minutes)",
    setting_poll_interval_min_hint: "How often each feed is fetched.",
    setting_batch_limit_label: "Batch limit",
    setting_batch_limit_hint: "Maximum articles per get_pending_articles.",
    setting_min_articles_label: "Minimum for a digest",
    setting_min_articles_hint: "No digest is written while fewer articles are pending; they wait for the next one and do not expire. 0 = no minimum. “Create now” ignores it.",
    setting_auto_ack_days_label: "Auto-acknowledge (days)",
    setting_auto_ack_days_hint: "Articles pending for longer are acknowledged automatically.",
    setting_teaser_chars_label: "Teaser length (characters)",
    setting_teaser_chars_hint: "Length of the summary per article for the AI.",
    setting_article_chars_label: "Article text (characters)",
    setting_article_chars_hint: "How much of the full article the AI gets per article, on top of the teaser. Less if a batch is large; 0 = teasers only.",
    setting_retention_days_label: "Retention (days)",
    setting_retention_days_hint: "Acknowledged articles are deleted afterwards; starred ones are kept.",
    setting_stale_ack_hours_label: "Acknowledgement warning (hours)",
    setting_stale_ack_hours_hint: "When the dashboard warns that no acknowledgement arrived.",
    // Messages with placeholders (%{name}) and plurals (.one / .other)
    oauth_redirect_not_allowed: |uri| {
        format!("The redirect address {uri} is not allowed (OXWIRE_OAUTH_REDIRECT_URIS).")
    },
    login_password_too_short: |min| format!("The password needs at least {min} characters."),
    login_locked: |count| {
        if count == 1 {
            "Too many failed attempts. Please try again in a minute.".into()
        } else {
            format!("Too many failed attempts. Please try again in {count} minutes.")
        }
    },
    login_signed_out_others: |count| {
        if count == 1 {
            "Signed out 1 other session.".into()
        } else {
            format!("Signed out {count} other sessions.")
        }
    },
    dashboard_digests: |count| {
        if count == 1 {
            "1 digest".into()
        } else {
            format!("{count} digests")
        }
    },
    dashboard_last_run: |when, what| format!("Last run {when}: {what}"),
    dashboard_runs: |count| {
        if count == 1 {
            "1 run".into()
        } else {
            format!("{count} runs")
        }
    },
    dashboard_feeds_healthy: |interval| format!("all healthy · every {interval} min"),
    dashboard_feeds_failing: |n, interval| format!("{n} failing · every {interval} min"),
    dashboard_minimum: |n| format!("next digest from {n} articles"),
    dashboard_oldest: |ago| format!("oldest {ago}"),
    dashboard_stale_warning: |hours| {
        format!("No digest acknowledged for over {hours} h – are the scheduled runs still working?")
    },
    feeds_filter_delete_confirm: |terms| {
        format!("Delete rule “{terms}”? Articles it already filtered stay read.")
    },
    feeds_filtered_existing: |count| {
        if count == 1 {
            "1 existing article filtered.".into()
        } else {
            format!("{count} existing articles filtered.")
        }
    },
    feeds_none_found: |url| {
        format!("No feed found at {url}. Please enter the feed address directly.")
    },
    feeds_choose_intro: |url, n| {
        format!("{url} offers {n} feeds. Which one do you want to subscribe to?")
    },
    feeds_found_and_added: |url, n| format!("Found and added feed {url}, {n} articles loaded."),
    feeds_added: |n| format!("Feed added, {n} articles loaded."),
    feeds_added_fetch_failed: |error| format!("Feed added, but fetching failed: {error}"),
    feeds_new_articles: |count| {
        if count == 1 {
            "1 new article.".into()
        } else {
            format!("{count} new articles.")
        }
    },
    feeds_fetch_failed: |error| format!("Fetch failed: {error}"),
    feeds_opml_imported: |added, existing| {
        format!("OPML imported: {added} new, {existing} already present")
    },
    feeds_opml_failed: |error| format!("Could not read OPML: {error}"),
    feeds_delete_confirm: |name| format!("Delete feed “{name}” and all its articles?"),
    topics_default_of_feeds: |count| {
        if count == 1 {
            "Default topic of 1 feed".into()
        } else {
            format!("Default topic of {count} feeds")
        }
    },
    topics_delete_confirm: |name| {
        format!("Delete topic “{name}”? Feeds lose it as their default topic.")
    },
    topics_reserved: |name| format!("“{name}” is the catch-all topic and always exists."),
    push_last_delivered: |ago| format!("last delivered {ago}"),
    push_test_sent: |count| {
        if count == 1 {
            "Test notification sent to 1 device".into()
        } else {
            format!("Test notification sent to {count} devices")
        }
    },
    push_test_failed: |n| format!(", {n} failed"),
    push_test_removed: |n| format!(", {n} expired ones removed"),
    settings_client_revoke_confirm: |name| {
        format!("Disconnect client “{name}”? Scheduled runs will fail until you reconnect.")
    },
    settings_ack_all_text: |n| {
        format!(
            "Mark all {n} pending articles as done, e.g. after a long outage when you don't want a catch-up digest."
        )
    },
    settings_ack_all_confirm: |n| format!("Really acknowledge all {n} pending articles?"),
    settings_sessions_last_active: |n, ago| format!("{n}, last active {ago}"),
    settings_under_one_cent: "under 1 cent",
    settings_about: |amount| format!("about {amount}"),
    format_usd: |amount| format!("${amount}"),
    number_decimal_sep: ".",
    settings_invalid_time: |time| {
        format!("Invalid time {time}. Write times as HH:MM, e.g. 07:00, 18:00.")
    },
    settings_invalid_value: |key| format!("Invalid value for {key}."),
    settings_acked_manually: |count| {
        if count == 1 {
            "1 pending article acknowledged manually.".into()
        } else {
            format!("{count} pending articles acknowledged manually.")
        }
    },
    articles_counts: |unread, pending| {
        format!("{unread} unread · {pending} pending for the digest")
    },
    articles_marked_read: |count| {
        if count == 1 {
            "1 article marked as read.".into()
        } else {
            format!("{count} articles marked as read.")
        }
    },
    language_english_name: "English",
    digest_default_title: |date| format!("Digest of {date}"),
    push_new_digests: |n| format!("{n} new digests"),
    push_stories: |count| {
        if count == 1 {
            "1 story".into()
        } else {
            format!("{count} stories")
        }
    },
    format_datetime: "%Y-%m-%d %H:%M",
    format_date: "%Y-%m-%d",
    format_date_short: "%b %-d",
    stat_range: "Period",
    stat_range_days: |d| {
        if d == 365 {
            "1 year".into()
        } else {
            format!("{d} days")
        }
    },
    stat_published: "Articles published",
    stat_per_day: |n| format!("Ø {n} per day"),
    stat_active_feeds: "Active feeds",
    stat_silent: |n| match n {
        0 => "every feed published something".into(),
        n => format!("{n} without new articles"),
    },
    stat_top_feed: "Most active feed",
    stat_n_articles: |count, n| {
        if count == 1 {
            "1 article".into()
        } else {
            format!("{n} articles")
        }
    },
    stat_chart_day: "Articles per day",
    stat_chart_week: "Articles per week",
    stat_week_of: |d| format!("Week of {d}"),
    stat_as_table: "Show as table",
    stat_col_date: "Date",
    stat_no_articles: "No articles in this period.",
    stat_by_feed: "Articles by feed",
    stat_col_per_day: "Ø per day",
    stat_col_share: "Share",
    stat_col_latest: "Latest",
    stat_hint: |days| {
        format!(
            "Counts what the feeds have delivered since you subscribed, by publication date. Articles are stored for {days} days (Settings → Retention), so longer periods are not offered."
        )
    },
    ago_future: "in the future",
    ago_now: "just now",
    ago_minutes: |count| {
        if count == 1 {
            "1 min ago".into()
        } else {
            format!("{count} min ago")
        }
    },
    ago_hours: |count| {
        if count == 1 {
            "1 h ago".into()
        } else {
            format!("{count} h ago")
        }
    },
    ago_days: |count| {
        if count == 1 {
            "1 day ago".into()
        } else {
            format!("{count} days ago")
        }
    },
    ago_never: "never",
    kb: Kb {
        everywhere: "Everywhere",
        dashboard: "Dashboard",
        articles: "Articles",
        starred: "Starred",
        search: "Search",
        this_help: "This help",
        article_list: "Article list",
        next_prev_article: "Next / previous article",
        open_article: "Open article",
        original_new_tab: "Original in new tab",
        toggle_read: "Read / unread",
        star: "Star",
        load_older: "Load older",
        mark_all_read: "Mark all as read",
        reading: "Reading",
        older_newer_article: "Older / newer article",
        next_unread: "Next unread",
        back_to_list: "Back to list",
        load_full_article: "Load full article",
        mark_unread: "Mark unread",
        title: "Keyboard shortcuts",
    },
};
