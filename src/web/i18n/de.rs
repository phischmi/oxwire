//! German texts.

use super::tr::*;

pub static TR: Tr = Tr {
    // UI texts
    filter_rule: "Regel",
    choose_feed_title: "Feed auswählen",
    subscribe: "Abonnieren",
    feed_url_hint: "Eine Website-Adresse reicht – oxwire sucht den Feed selbst.",
    shortcuts_hint: "Tipp: Mit ? siehst du alle Tastenkürzel (j/k blättern, m gelesen, s markieren).",
    filters_title: "Filterregeln",
    filters_intro: "Gefilterte Artikel landen in keinem Digest und gelten als gelesen, auch in Reader-Apps. Stichwörter mit Komma trennen; sie treffen ganze Wörter, ohne Groß-/Kleinschreibung. Ein * am Anfang oder Ende erlaubt längere Wörter (fußball* trifft auch „Fußballspiel“).",
    no_filters: "Noch keine Filterregeln.",
    filter_block: "Ausblenden, wenn",
    filter_keep: "Nur behalten, wenn",
    filter_field_title: "Titel",
    filter_field_text: "Titel oder Teaser",
    filter_field_url: "Link-Adresse",
    filter_contains: "enthält",
    filter_terms_placeholder: "Anzeige, Gewinnspiel, fußball*",
    filter_terms: "Stichwörter",
    filter_scope: "Gilt für",
    filter_hits: "Treffer",
    filter_all_feeds: "Alle Feeds",
    filter_apply_existing: "Auch auf vorhandene offene und ungelesene Artikel anwenden",
    add_filter: "Regel anlegen",
    filter_keep_hint: "„Nur behalten“ gilt pro Feed: Hat ein Feed solche Regeln, bleibt nur, was mindestens eine davon trifft.",
    login_title: "Anmelden",
    login_button: "Anmelden",
    setup_title: "oxwire einrichten",
    setup_intro: "Lege das Passwort für die Weboberfläche fest. Zur Sicherheit brauchst du dafür den Einrichtungscode, den oxwire beim Start ins Log schreibt.",
    setup_code: "Einrichtungscode",
    setup_code_hint: "Zu finden mit: docker compose logs oxwire | grep setup",
    setup_button: "Passwort festlegen",
    new_login_password: "Neues Passwort",
    repeat_password: "Passwort wiederholen",
    current_password: "Aktuelles Passwort",
    change_password: "Passwort ändern",
    login_section: "Anmeldung",
    active_sessions: "Angemeldete Browser",
    logout: "Abmelden",
    logout_others: "Alle anderen abmelden",
    forgot_password_hint: "Passwort vergessen? Auf dem Server „docker compose exec oxwire /oxwire reset-password“ ausführen, dann neu einrichten.",
    login_proxy_hint: "Die Anmeldung übernimmt der Reverse-Proxy (OXWIRE_UI_AUTH=proxy).",
    nav_dashboard: "Dashboard",
    nav_articles: "Lesen",
    nav_feeds: "Feeds",
    nav_topics: "Themen",
    nav_digests: "Archiv",
    nav_stats: "Statistik",
    nav_settings: "Einstellungen",
    switch_lang: "Switch to English",
    toggle_theme: "Darstellung",
    source_code: "Quellcode",
    footer_credit: "mit ❤️ und 🤖 programmiert",
    poll_all: "Alle Feeds jetzt abrufen",
    last_ack: "Letzte Quittierung",
    last_ai_fetch: "Letzter Abruf durch die KI",
    pending_for_digest: "Offen für den Digest",
    unread: "Ungelesen",
    unread_lc: "ungelesen",
    read_now: "Jetzt lesen",
    failing_feeds: "Fehlerhafte Feeds",
    feed: "Feed",
    error: "Fehler",
    last_ok: "zuletzt OK",
    retry: "Erneut versuchen",
    latest_unread: "Neu und ungelesen",
    all: "Alle",
    no_unread: "Alles gelesen.",
    last_digest: "Letzter Digest",
    read_digest: "Ganzen Digest lesen",
    no_digest_yet: "Noch kein Digest da. Er erscheint, sobald der Assistent ihn mit ack_batch übergibt.",
    export_opml: "OPML exportieren",
    add_feed: "Feed hinzufügen",
    feed_url: "Feed- oder Website-Adresse",
    name: "Name",
    optional: "optional",
    from_feed: "aus dem Feed übernehmen",
    default_topic: "Standardthema",
    default_topic_hint_short: "nur Hinweis für die KI",
    default_topic_hint: "Nur ein Hinweis – die KI ordnet jeden Artikel einzeln zu.",
    none_option: "– keins –",
    add_and_fetch: "Hinzufügen und abrufen",
    no_feeds: "Noch keine Feeds. Füge oben einen hinzu oder importiere eine OPML-Datei.",
    status: "Status",
    unread_total: "Ungelesen / gesamt",
    import_opml: "OPML importieren",
    opml_file: "OPML-Datei",
    or_paste_opml: "… oder OPML-Text einfügen",
    create_topics_from_folders: "Fehlende Themen aus OPML-Ordnern anlegen",
    opml_import_hint: "Ordnernamen, die einem vorhandenen Thema entsprechen, werden als Standardthema übernommen. Bereits vorhandene Feeds werden übersprungen.",
    import: "Importieren",
    disabled: "deaktiviert",
    fetched: "abgerufen",
    fetch_now: "Jetzt abrufen",
    edit: "Bearbeiten",
    delete: "Löschen",
    back: "Zurück",
    custom_name: "Eigener Name",
    feed_active: "Feed aktiv (wird abgerufen)",
    save: "Speichern",
    stored: "gespeichert",
    pending_lc: "offen für den Digest",
    website: "Website",
    latest_of_feed: "Neueste Artikel dieses Feeds",
    no_articles_yet: "Noch keine Artikel.",
    delete_feed: "Feed löschen",
    delete_feed_hint: "Löscht den Feed und alle seine gespeicherten Artikel.",
    topics_intro: "Die feste Themenliste für deinen Digest. Die Beschreibung hilft der KI bei der Zuordnung, also lieber konkret formulieren (z. B. „Bundes- und Landespolitik, Wahlen, Gesetzgebung; keine Wirtschaftspolitik“). Die Reihenfolge bestimmt die Gliederung.",
    new_topic: "Neues Thema",
    order: "Reihenfolge",
    description: "Beschreibung",
    topic_desc_placeholder: "Was gehört in dieses Thema, was nicht?",
    create: "Anlegen",
    read_topic: "Artikel lesen",
    always_present: "immer vorhanden",
    fallback_description: "Auffangthema für alles, was keinem anderen Thema eindeutig zugeordnet werden kann. Es steht im Digest immer am Ende. Der Name wird so an die KI übergeben und lässt sich ändern.",
    starred: "Gemerkt",
    filter_search: "Filter und Suche",
    search: "Suche",
    search_placeholder: "Volltext in Titel und Teaser",
    all_feeds: "alle Feeds",
    all_topics: "alle Themen",
    digest_status: "Digest-Status",
    any: "egal",
    status_open: "offen",
    status_acked: "quittiert",
    apply: "Anzeigen",
    reset: "Zurücksetzen",
    search_ignores_filters: "Die Suche ignoriert Feed-, Themen- und Statusfilter.",
    mark_all_read: "Alle als gelesen markieren",
    mark_all_read_confirm: "Alle angezeigten ungelesenen Artikel als gelesen markieren?",
    all_read: "Alles gelesen. 🎉",
    no_articles_found: "Keine Artikel gefunden.",
    older: "Ältere",
    newer: "Neuere",
    badge_read: "gelesen",
    badge_open: "offen",
    badge_open_hint: "Kommt in den nächsten Digest",
    badge_acked_hint: "Bereits im Digest berücksichtigt oder quittiert",
    mark_read: "Gelesen",
    mark_unread: "Ungelesen",
    star: "Merken",
    unstar: "Nicht mehr merken",
    original: "Original",
    back_to_list: "Zur Liste",
    next_unread: "Nächster ungelesener",
    open_original: "Original öffnen",
    digest_archive: "Digest-Archiv",
    atom_feed: "Atom-Feed",
    no_digests: "Noch keine Digests archiviert. Sie erscheinen hier, sobald der Assistent einen Digest mit ack_batch übergibt.",
    articles_lc: "Artikel",
    source: "Quelle",
    delete_digest: "Digest löschen",
    delete_digest_confirm: "Diesen Digest aus dem Archiv löschen?",
    consent_failed: "Verbindung nicht möglich",
    consent_retry: "Starte die Verbindung im Client (z. B. claude.ai → Connector) erneut.",
    consent_title: "Zugriff erlauben?",
    consent_wants: "möchte auf deinen oxwire-MCP-Server zugreifen.",
    consent_scope: "Der Client kann danach offene Artikel lesen, Batches quittieren, Digests archivieren und Artikel durchsuchen. Feeds und Einstellungen kann er nicht ändern.",
    consent_redirect: "Weiterleitung an",
    allow: "Erlauben",
    deny: "Ablehnen",
    consent_revoke_hint: "Verbundene Clients kannst du jederzeit trennen unter",
    fetch_and_digest: "Abruf & Digest",
    skip_read_label: "Gelesene Artikel nicht in den Digest aufnehmen",
    skip_read_hint: "Was du hier oder in einer Reader-App schon gelesen hast, bekommt die KI nicht mehr. Markierst du es wieder als ungelesen, kommt es zurück, solange es noch nicht quittiert ist.",
    read_on_ack_label: "Artikel nach dem Digest als gelesen markieren",
    read_on_ack_hint: "Sobald die KI einen Batch quittiert, gelten seine Artikel als gelesen – auch in Reader-Apps. Aus lässt du sie ungelesen und liest sie selbst weiter.",
    merge_unread_label: "Ungelesenen Digest in den nächsten übernehmen",
    merge_unread_hint: "Hast du den letzten Digest noch nicht gelesen, wenn der nächste entsteht, wandern seine Meldungen in den neuen – bei Neuigkeiten aktualisiert – und der alte gilt als gelesen. Meldungen, die älter als drei Tage sind, entfallen.",
    preferences_label: "Vorgaben für den Digest",
    preferences_hint: "Was die KI bei jedem Digest beachten soll: was dich besonders interessiert, was kürzer ausfallen oder wegbleiben darf, Ton und Länge. Wirkt ab dem nächsten Lauf.",
    preferences_placeholder: "z. B. Lokalpolitik ausführlich, Sport nur bei großen Ereignissen, keine Promi-Meldungen.",
    page_images_label: "Fehlende Vorschaubilder von der Artikelseite holen",
    page_images_hint: "Liefert ein Feed kein Bild, übernimmt oxwire das Vorschaubild der Artikelseite (og:image). Gilt für neue Artikel (letzte 3 Tage). Zeigt eine Seite überall dasselbe Bild (etwa ihr Logo), wird es nicht verwendet.",
    full_text_label: "Vollständige Artikel laden",
    full_text_hint: "Liefert ein Feed nur eine Vorschau, lädt oxwire die Artikelseite und übernimmt den eigentlichen Text – wie die Leseansicht im Browser. Gilt für neue Artikel (letzte 3 Tage) in der Weboberfläche und in Reader-Apps. Bei Bezahlschranken, Cookie-Bannern oder Seiten, die nur per JavaScript laden, bleibt die Vorschau. Einzelne Feeds lassen sich abweichend einstellen.",
    feed_full_text: "Vollständige Artikel",
    full_text_default: "Wie in den Einstellungen",
    full_text_on: "An",
    full_text_off: "Aus",
    feed_full_text_hint: "Lädt bei Feeds mit Vorschau die Artikelseite. Wirkt auf neue Artikel.",
    feed_boilerplate: "Wiederkehrende Blöcke entfernen",
    feed_boilerplate_hint: "Entfernt Kästen, die der Feed in viele Artikel einfügt – etwa Werbung, Spendenaufrufe oder „Folge uns“-Leisten. oxwire erkennt sie selbst, sobald sie sich in mehreren Artikeln wiederholen, und bereinigt dann auch ältere Artikel.",
    feed_boilerplate_found: "Derzeit erkannt",
    boilerplate_removed: "Entfernte wiederkehrende Blöcke",
    load_full_article: "Vollständigen Artikel laden",
    full_article_loaded: "Vollständiger Artikel von der Webseite",
    full_article_badge: "Volltext",
    default_value: "Standard",
    empty_is_default: "leer lassen = Standard",
    reader_apps: "Reader-Apps (Google-Reader-API)",
    reader_apps_intro: "Apps wie Capy Reader, Reeder, NetNewsWire, FeedMe oder ReadYou können oxwire als Sync-Server nutzen. Gelesen- und Gemerkt-Status landen dann hier und umgekehrt. Als Kontotyp „FreshRSS“ oder „Google Reader API“ wählen.",
    server_url: "Server-URL",
    username: "Benutzername",
    password: "Passwort",
    password_shown_once: "Wird nur jetzt angezeigt. In der App eintragen; ein neues Passwort meldet alle Apps ab.",
    password_set: "gesetzt",
    password_not_set: "nicht gesetzt – Schnittstelle aus",
    signed_in_apps: "Angemeldete Apps",
    new_password: "Neues Passwort erzeugen",
    enable_reader_api: "Aktivieren und Passwort erzeugen",
    disable_reader_api: "Deaktivieren",
    reader_apps_hint: "Wenn dein Reverse-Proxy eine eigene Anmeldung vorschaltet, müssen /accounts/ClientLogin und /reader/api/0/ ohne sie erreichbar sein (siehe docker-compose.yml).",
    mcp_connector: "MCP-Connector",
    mcp_url_intro: "Server-URL für claude.ai (Einstellungen → Connectors → Eigenen Connector hinzufügen):",
    mcp_auth_hint: "Authentifizierung per OAuth: Beim Verbinden öffnet sich die Freigabeseite von oxwire. Dort meldest du dich an und gibst den Zugriff frei.",
    mcp_static_token_active: "Zusätzlich ist ein statisches Token (OXWIRE_MCP_TOKEN) aktiv.",
    connected_clients: "Verbundene Clients",
    no_clients: "Noch kein Client verbunden.",
    connected_since: "Verbunden seit",
    last_active: "Zuletzt aktiv",
    disconnect: "Trennen",
    atom_title: "Atom-Feed der Digests",
    atom_intro: "Abonniere deine archivierten Digests in einem Feed-Reader:",
    atom_secret_hint: "Die URL enthält ein Geheimnis – nicht weitergeben. Ändern über OXWIRE_DIGEST_FEED_TOKEN.",
    atom_disabled: "Deaktiviert. Setze OXWIRE_DIGEST_FEED_TOKEN (mind. 16 Zeichen), um ihn zu aktivieren.",
    language: "Sprache",
    language_hint: "Gilt für die Weboberfläche in diesem Browser. Die Sprache des Digests bestimmt dein Prompt.",
    appearance: "Darstellung",
    appearance_hint: "„System“ folgt der Hell/Dunkel-Einstellung deines Geräts und wechselt mit ihr. Gilt für diesen Browser; der Knopf oben rechts schaltet ebenfalls durch.",
    api_digest: "Digest per API",
    api_digest_intro: "oxwire schreibt die Digests zu festen Uhrzeiten selbst, über die Claude-API oder eine OpenAI-kompatible API (OpenAI, Ollama, LM Studio, …). Dafür braucht es weder die Claude-App noch eine geplante Aufgabe. Der MCP-Connector funktioniert weiterhin.",
    api_key_missing: "Keine API eingerichtet. Für Claude: einen Schlüssel in der Claude Console anlegen und als OXWIRE_ANTHROPIC_API_KEY in die .env eintragen (Abrechnung pro Token, getrennt vom Claude-Abo). Für OpenAI: OXWIRE_OPENAI_API_KEY. Für einen lokalen Server wie Ollama: OXWIRE_OPENAI_BASE_URL, z. B. http://ollama:11434/v1. Danach den Container neu erstellen (docker compose up -d).",
    api_enabled_label: "Digests zu diesen Uhrzeiten erstellen",
    api_times_label: "Uhrzeiten",
    api_times_hint: "Zum Beispiel 07:00, 18:00. Sind keine Artikel offen, entfällt der Lauf und kostet nichts.",
    api_model_label: "Modell",
    api_model_hint: "Kosten pro Digest, grob geschätzt für 150 Artikel mit Anreißern nach Listenpreis. Mit Volltext deutlich mehr.",
    api_lang_label: "Sprache des Digests",
    api_run_now: "Jetzt erstellen",
    feedback_more: "Mehr davon",
    feedback_less: "Weniger davon",
    feedback_title: "Dein Feedback",
    feedback_intro: "Mit den Daumen unter jeder Story im Digest sagst du, wovon du mehr oder weniger lesen willst. Die neuesten Bewertungen (60 Tage) bekommt das Modell beim nächsten Digest als Beispiele mit.",
    feedback_empty: "Noch kein Feedback. Die Daumen findest du unter jeder Story im Digest.",
    push_title: "Push-Benachrichtigungen",
    push_intro: "Lass dich benachrichtigen, sobald ein neuer Digest fertig ist. Das wird pro Gerät eingeschaltet: im Browser oder in der installierten App.",
    push_enable: "Auf diesem Gerät einschalten",
    push_disable: "Auf diesem Gerät ausschalten",
    push_active_here: "Dieses Gerät bekommt Benachrichtigungen.",
    push_unsupported: "Dieser Browser kann keine Push-Benachrichtigungen empfangen. Auf iPhone und iPad (ab iOS 16.4) klappt es nur in der installierten App: in Safari „Teilen → Zum Home-Bildschirm“, dann oxwire von dort öffnen und hier einschalten.",
    push_denied: "Benachrichtigungen sind für oxwire blockiert. Erlaube sie in den Website- bzw. App-Einstellungen und lade die Seite neu.",
    push_needs_https: "Push-Benachrichtigungen brauchen HTTPS. Setze OXWIRE_PUBLIC_URL auf die https-Adresse, unter der du oxwire öffnest.",
    push_devices: "Geräte",
    push_none: "Noch kein Gerät.",
    push_test: "Testnachricht senden",
    push_remove: "Entfernen",
    api_running: "Läuft gerade …",
    api_provider_label: "Anbieter",
    api_provider_claude: "Claude-API",
    api_provider_openai: "OpenAI-kompatible API",
    api_openai_model_hint: "Name des Modells, wie ihn der Server kennt. Kosten zeigt oxwire hier nicht an, nur Tokens. Server:",
    theme_system: "System",
    theme_light: "Hell",
    theme_dark: "Dunkel",
    maintenance: "Wartung",
    ack_all: "Alle offenen quittieren",
    // Messages
    oauth_client_id_missing: "client_id fehlt.",
    oauth_redirect_uri_missing: "redirect_uri fehlt.",
    oauth_client_metadata: "Client-Metadaten",
    oauth_unknown_client: "Unbekannter Client. Bitte den Connector neu hinzufügen.",
    oauth_redirect_uri_not_registered: "redirect_uri ist für diesen Client nicht registriert.",
    oauth_unnamed_client: "Unbenannter Client",
    oauth_request_expired: "Die Anfrage ist abgelaufen. Bitte die Verbindung neu starten.",
    login_passwords_differ: "Die beiden Passwörter stimmen nicht überein.",
    login_password_too_long: "Das Passwort ist zu lang.",
    login_wrong_password: "Falsches Passwort.",
    login_setup_code_wrong: "Der Einrichtungscode stimmt nicht. Du findest ihn im Log des Containers.",
    login_current_password_wrong: "Das aktuelle Passwort stimmt nicht.",
    login_password_changed: "Passwort geändert. Andere Geräte wurden abgemeldet.",
    digests_digest_deleted: "Digest gelöscht.",
    dashboard_today: "heute",
    dashboard_tomorrow: "morgen",
    dashboard_next_run: "nächster Lauf",
    dashboard_off: "Aus",
    dashboard_switch_on_in_settings: "in den Einstellungen einschalten",
    dashboard_no_run_yet: "Noch kein Lauf",
    dashboard_running: "läuft",
    dashboard_nothing_pending: "nichts offen",
    dashboard_too_few: "zu wenige Artikel",
    dashboard_failed: "fehlgeschlagen",
    dashboard_estimated: "(geschätzt)",
    dashboard_this_month: "Diesen Monat",
    number_thousands_sep: ".",
    dashboard_no_api_set_up: "Keine API eingerichtet.",
    dashboard_digest_already_running: "Es läuft schon ein Digest.",
    dashboard_digest_started: "Digest wird erstellt. Das dauert meist ein bis zwei Minuten; lade die Seite danach neu.",
    dashboard_none_yet: "Noch keine",
    dashboard_never: "Noch nie",
    dashboard_all_done: "alles erledigt",
    dashboard_fetch_started: "Abruf gestartet",
    dashboard_fetching_all_feeds: "Abruf aller Feeds gestartet.",
    feeds_keyword_missing: "Bitte mindestens ein Stichwort angeben.",
    feeds_filter_rule_added: "Filterregel angelegt.",
    feeds_filter_rule_deleted: "Filterregel gelöscht.",
    feeds_url_missing: "Bitte eine Feed- oder Website-Adresse angeben (http oder https).",
    feeds_feed_already_exists: "Dieser Feed ist bereits vorhanden.",
    feeds_url_taken: "Diese URL gehört bereits zu einem anderen Feed.",
    feeds_feed_saved: "Feed gespeichert.",
    feeds_feed_deleted: "Feed gelöscht.",
    feeds_no_opml_file_selected: "Keine OPML-Datei ausgewählt.",
    feeds_invalid: "ungültig",
    feeds_with_default_topic: "mit Standardthema",
    feeds_topics_created: "Themen angelegt",
    common_invalid_url: "Ungültige URL.",
    common_only_http: "Nur http- und https-Feeds werden unterstützt.",
    common_filtered: "gefiltert",
    common_auto_ack: "Auto-Quittierung",
    common_initial_import: "Erstimport",
    common_acknowledged_manually: "manuell quittiert",
    topics_name_empty: "Der Name darf nicht leer sein.",
    topics_name_too_long: "Der Name ist zu lang (max. 60 Zeichen).",
    topics_name_exists: "Ein Thema mit diesem Namen existiert bereits.",
    topics_topic_created: "Thema angelegt.",
    topics_topic_saved: "Thema gespeichert.",
    topics_topic_deleted: "Thema gelöscht.",
    topics_catch_all_topic_renamed: "Auffangthema umbenannt.",
    push_device_removed: "Gerät entfernt.",
    push_test_message: "Push-Nachrichten funktionieren. So meldet sich oxwire bei neuen Digests.",
    settings_unnamed: "Unbenannt",
    settings_metadata_document: "Metadata-Dokument",
    settings_registered: "Registriert",
    settings_none: "keine",
    settings_time_missing: "Gib mindestens eine Uhrzeit an.",
    settings_model_missing: "Gib den Namen des Modells an, z. B. gpt-5-mini oder llama3.3.",
    settings_settings_saved: "Einstellungen gespeichert.",
    settings_reader_disabled: "Reader-Schnittstelle deaktiviert, alle Apps abgemeldet.",
    settings_reader_user_invalid: "Benutzername: 1–60 Zeichen, keine Leerzeichen.",
    settings_reader_password_generated: "Neues Passwort erzeugt. Bisher angemeldete Apps müssen sich neu anmelden.",
    settings_feedback_deleted: "Feedback gelöscht.",
    settings_client_revoked: "Client getrennt. Seine Tokens sind ungültig.",
    articles_articles: "Artikel",
    articles_full_article_loaded: "Vollständiger Artikel geladen.",
    articles_fulltext_kept: "Die Webseite liefert keinen passenden längeren Text als der Feed, z. B. wegen einer Bezahlschranke, eines Cookie-Banners oder weil sie nur per JavaScript lädt.",
    articles_could_not_load_article: "Artikel konnte nicht geladen werden",
    // Settings fields
    setting_poll_interval_min_label: "Poll-Intervall (Minuten)",
    setting_poll_interval_min_hint: "Wie oft jeder Feed abgerufen wird.",
    setting_batch_limit_label: "Batch-Limit",
    setting_batch_limit_hint: "Maximale Artikel pro get_pending_articles.",
    setting_min_articles_label: "Mindestanzahl für einen Digest",
    setting_min_articles_hint: "Sind weniger Artikel offen, wird kein Digest erstellt; sie warten auf den nächsten und verfallen nicht. 0 = keine Grenze. „Jetzt erstellen“ ignoriert sie.",
    setting_auto_ack_days_label: "Auto-Quittierung (Tage)",
    setting_auto_ack_days_hint: "Artikel, die länger offen sind, werden automatisch quittiert.",
    setting_teaser_chars_label: "Teaser-Länge (Zeichen)",
    setting_teaser_chars_hint: "Länge der Zusammenfassung pro Artikel für die KI.",
    setting_article_chars_label: "Artikeltext (Zeichen)",
    setting_article_chars_hint: "So viel vom vollständigen Artikel bekommt die KI pro Artikel zusätzlich zum Teaser. Bei großen Batches weniger; 0 = nur Teaser.",
    setting_retention_days_label: "Aufbewahrung (Tage)",
    setting_retention_days_hint: "Quittierte Artikel werden danach gelöscht, gemerkte bleiben.",
    setting_stale_ack_hours_label: "Warnschwelle Quittierung (Stunden)",
    setting_stale_ack_hours_hint: "Ab wann das Dashboard warnt, dass keine Quittierung kam.",
    // Messages with placeholders (%{name}) and plurals (.one / .other)
    oauth_redirect_not_allowed: |uri| {
        format!(
            "Die Weiterleitungsadresse {uri} ist nicht freigegeben (OXWIRE_OAUTH_REDIRECT_URIS)."
        )
    },
    login_password_too_short: |min| format!("Das Passwort braucht mindestens {min} Zeichen."),
    login_locked: |count| {
        if count == 1 {
            "Zu viele Fehlversuche. Bitte in einer Minute erneut versuchen.".into()
        } else {
            format!("Zu viele Fehlversuche. Bitte in {count} Minuten erneut versuchen.")
        }
    },
    login_signed_out_others: |count| {
        if count == 1 {
            "1 andere Sitzung abgemeldet.".into()
        } else {
            format!("{count} andere Sitzungen abgemeldet.")
        }
    },
    dashboard_digests: |count| {
        if count == 1 {
            "1 Digest".into()
        } else {
            format!("{count} Digests")
        }
    },
    dashboard_last_run: |when, what| format!("Letzter Lauf {when}: {what}"),
    dashboard_runs: |count| {
        if count == 1 {
            "1 Lauf".into()
        } else {
            format!("{count} Läufe")
        }
    },
    dashboard_feeds_healthy: |interval| format!("alle ohne Fehler · alle {interval} Min."),
    dashboard_feeds_failing: |n, interval| format!("{n} mit Fehlern · alle {interval} Min."),
    dashboard_minimum: |n| format!("nächster Digest ab {n} Artikeln"),
    dashboard_oldest: |ago| format!("ältester {ago}"),
    dashboard_stale_warning: |hours| {
        format!("Seit über {hours} Std. kein Digest quittiert – laufen die geplanten Läufe noch?")
    },
    feeds_filter_delete_confirm: |terms| {
        format!("Regel „{terms}“ löschen? Bereits gefilterte Artikel bleiben gelesen.")
    },
    feeds_filtered_existing: |count| {
        if count == 1 {
            "1 vorhandener Artikel ausgefiltert.".into()
        } else {
            format!("{count} vorhandene Artikel ausgefiltert.")
        }
    },
    feeds_none_found: |url| {
        format!("Unter {url} wurde kein Feed gefunden. Gib die Adresse des Feeds direkt an.")
    },
    feeds_choose_intro: |url, n| {
        format!("{url} bietet {n} Feeds an. Welchen möchtest du abonnieren?")
    },
    feeds_found_and_added: |url, n| {
        format!("Feed {url} gefunden und hinzugefügt, {n} Artikel geladen.")
    },
    feeds_added: |n| format!("Feed hinzugefügt, {n} Artikel geladen."),
    feeds_added_fetch_failed: |error| {
        format!("Feed hinzugefügt, aber der Abruf schlug fehl: {error}")
    },
    feeds_new_articles: |count| {
        if count == 1 {
            "1 neuer Artikel.".into()
        } else {
            format!("{count} neue Artikel.")
        }
    },
    feeds_fetch_failed: |error| format!("Abruf fehlgeschlagen: {error}"),
    feeds_opml_imported: |added, existing| {
        format!("OPML importiert: {added} neu, {existing} bereits vorhanden")
    },
    feeds_opml_failed: |error| format!("OPML konnte nicht gelesen werden: {error}"),
    feeds_delete_confirm: |name| format!("Feed „{name}“ und alle seine Artikel löschen?"),
    topics_default_of_feeds: |count| {
        if count == 1 {
            "Standardthema von 1 Feed".into()
        } else {
            format!("Standardthema von {count} Feeds")
        }
    },
    topics_delete_confirm: |name| {
        format!("Thema „{name}“ löschen? Feeds verlieren damit ihr Standardthema.")
    },
    topics_reserved: |name| format!("„{name}“ ist das Auffangthema und immer vorhanden."),
    push_last_delivered: |ago| format!("zuletzt zugestellt {ago}"),
    push_test_sent: |count| {
        if count == 1 {
            "Testnachricht an 1 Gerät gesendet".into()
        } else {
            format!("Testnachricht an {count} Geräte gesendet")
        }
    },
    push_test_failed: |n| format!(", {n} fehlgeschlagen"),
    push_test_removed: |n| format!(", {n} abgelaufene entfernt"),
    settings_client_revoke_confirm: |name| {
        format!(
            "Client „{name}“ trennen? Geplante Läufe schlagen danach fehl, bis du neu verbindest."
        )
    },
    settings_ack_all_text: |n| {
        format!(
            "Alle {n} offenen Artikel als erledigt markieren, z. B. nach einem langen Ausfall, wenn du keinen Nachhol-Digest möchtest."
        )
    },
    settings_ack_all_confirm: |n| format!("Wirklich alle {n} offenen Artikel quittieren?"),
    settings_sessions_last_active: |n, ago| format!("{n}, zuletzt aktiv {ago}"),
    settings_under_one_cent: "unter 1 Cent",
    settings_about: |amount| format!("ca. {amount}"),
    format_usd: |amount| format!("{amount} $"),
    number_decimal_sep: ",",
    settings_invalid_time: |time| {
        format!("Ungültige Uhrzeit {time}. Schreib sie als HH:MM, z. B. 07:00, 18:00.")
    },
    settings_invalid_value: |key| format!("Ungültiger Wert für {key}."),
    settings_acked_manually: |count| {
        if count == 1 {
            "1 offener Artikel manuell quittiert.".into()
        } else {
            format!("{count} offene Artikel manuell quittiert.")
        }
    },
    articles_counts: |unread, pending| {
        format!("{unread} ungelesen · {pending} offen für den Digest")
    },
    articles_marked_read: |count| {
        if count == 1 {
            "1 Artikel als gelesen markiert.".into()
        } else {
            format!("{count} Artikel als gelesen markiert.")
        }
    },
    language_english_name: "German",
    digest_default_title: |date| format!("Digest vom {date}"),
    push_new_digests: |n| format!("{n} neue Digests"),
    push_stories: |count| {
        if count == 1 {
            "1 Story".into()
        } else {
            format!("{count} Storys")
        }
    },
    format_datetime: "%d.%m.%Y, %H:%M",
    format_date: "%d.%m.%Y",
    format_date_short: "%-d.%-m.",
    stat_range: "Zeitraum",
    stat_range_days: |d| {
        if d == 365 {
            "1 Jahr".into()
        } else {
            format!("{d} Tage")
        }
    },
    stat_published: "Veröffentlichte Artikel",
    stat_per_day: |n| format!("Ø {n} pro Tag"),
    stat_active_feeds: "Aktive Feeds",
    stat_silent: |n| match n {
        0 => "jeder Feed hat etwas veröffentlicht".into(),
        n => format!("{n} ohne neue Artikel"),
    },
    stat_top_feed: "Aktivster Feed",
    stat_n_articles: |_, n| format!("{n} Artikel"),
    stat_chart_day: "Artikel pro Tag",
    stat_chart_week: "Artikel pro Woche",
    stat_week_of: |d| format!("Woche ab {d}"),
    stat_as_table: "Als Tabelle anzeigen",
    stat_col_date: "Datum",
    stat_no_articles: "Keine Artikel in diesem Zeitraum.",
    stat_by_feed: "Artikel nach Feed",
    stat_col_per_day: "Ø pro Tag",
    stat_col_share: "Anteil",
    stat_col_latest: "Neuester",
    stat_hint: |days| {
        format!(
            "Gezählt wird, was die Feeds seit dem Abonnieren geliefert haben, nach Veröffentlichungsdatum. Artikel werden {days} Tage gespeichert (Einstellungen → Aufbewahrung), längere Zeiträume gibt es deshalb nicht."
        )
    },
    ago_future: "in der Zukunft",
    ago_now: "gerade eben",
    ago_minutes: |count| {
        if count == 1 {
            "vor 1 Min.".into()
        } else {
            format!("vor {count} Min.")
        }
    },
    ago_hours: |count| {
        if count == 1 {
            "vor 1 Std.".into()
        } else {
            format!("vor {count} Std.")
        }
    },
    ago_days: |count| {
        if count == 1 {
            "vor 1 Tag".into()
        } else {
            format!("vor {count} Tagen")
        }
    },
    ago_never: "nie",
    kb: Kb {
        everywhere: "Überall",
        dashboard: "Übersicht",
        articles: "Artikel",
        starred: "Gemerkt",
        search: "Suchen",
        this_help: "Diese Hilfe",
        article_list: "Artikelliste",
        next_prev_article: "Nächster / vorheriger Artikel",
        open_article: "Artikel öffnen",
        original_new_tab: "Original in neuem Tab",
        toggle_read: "Gelesen / ungelesen",
        star: "Merken",
        load_older: "Ältere laden",
        mark_all_read: "Alle als gelesen markieren",
        reading: "Lesen",
        older_newer_article: "Älterer / neuerer Artikel",
        next_unread: "Nächster ungelesener",
        back_to_list: "Zurück zur Liste",
        load_full_article: "Vollständigen Artikel laden",
        mark_unread: "Als ungelesen markieren",
        title: "Tastenkürzel",
    },
};
