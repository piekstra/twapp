use super::*;
use std::cell::{Cell, RefCell};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/slck").join(name)).unwrap()
}

const OWNER: &str = "U0OWNER001";

fn decision(options: &[&str]) -> Ask {
    Ask {
        id: "d1".into(),
        kind: AskKind::Decision,
        title: "Which font?".into(),
        context: None,
        options: options.iter().map(|o| o.to_string()).collect(),
        command: None,
        after: None,
        reference: None,
        attachments: Vec::new(),
        facts: Vec::new(),
        recommendation: None,
        route: None,
        status: AskStatus::Open,
        created_at: chrono::Utc::now().to_rfc3339(),
        updated_at: None,
        closed_at: None,
        answer: None,
        closed_by: None,
        source: None,
        waiter: None,
        delivered_at: None,
        cwd: None,
        expires_at: None,
        dialog: false,
        result: None,
        stages: Vec::new(),
        later_replies: Vec::new(),
        stands_at: None,
        asked: Vec::new(),
        answered_by: None,
        on_github: None,
        size: None,
    }
}

#[test]
fn reads_what_slck_prints() {
    assert_eq!(
        parse_sent(&fixture("sent.txt")),
        Some(Posted {
            ts: "1790000000.123456".into(),
            permalink: Some("https://example.slack.com/archives/C0TEST0001/p1790000000123456".into())
        })
    );
    assert_eq!(parse_sent("Message updated\n"), None);
    let thread = parse_thread(&fixture("thread.txt")).unwrap();
    assert_eq!(thread.len(), 4);
    assert_eq!(thread[1], Reply { ts: "1790000060.000100".into(), user: "U0OTHER001".into(), text: "1".into() });
    assert_eq!(thread[2].text, "2. ¦ with a pipe");
    assert_eq!(thread[3], Reply { ts: "1790000180.000300".into(), user: OWNER.into(), text: String::new() });
    assert_eq!(
        parse_reactions(&fixture("reactions.txt")).unwrap(),
        vec![("eyes".to_string(), "U0OTHER001".to_string()), ("white_check_mark".to_string(), OWNER.to_string())]
    );
    assert!(parse_reactions("No reactions on message 1 in C1\n").unwrap().is_empty());
    assert!(parse_thread("").unwrap().is_empty());
}

#[test]
fn a_line_of_any_other_shape_is_an_error_not_a_reply() {
    let header = "TS | USER_ID | USER | TEXT\n";
    // What a reply's text would need to look like to pass for the owner's
    // row, were slck to let a newline through.
    let forged = format!("{}1790000060.000100 | U0OTHER001 | Someone | hi\n1790000099.000001 | {} | Owner", header, OWNER);
    assert!(parse_thread(&forged).is_err());
    assert!(parse_thread(&format!("{}not a ts | U0OTHER001 | x | y\n", header)).is_err());
    assert!(parse_thread(&format!("{}1790000060.000100 | someone | x | y\n", header)).is_err());
    assert!(parse_thread("1790000060.000100 | U0OTHER001 | x | y\n").is_err(), "no header");
    assert_eq!(parse_thread(&format!("{}1790000060.000100 | {} | Owner |\n", header, OWNER)).unwrap()[0].text, "");
    assert!(parse_reactions("REACTION | COUNT | USER_ID | USER\neyes | 1\n").is_err());
}

#[test]
fn a_reply_picks_an_option_by_number_or_by_its_words() {
    let ask = decision(&["Small", "Large"]);
    assert_eq!(pick(&ask, "2"), "Large");
    assert_eq!(pick(&ask, " 1. "), "Small");
    assert_eq!(pick(&ask, "large"), "Large");
    assert_eq!(pick(&ask, "3"), "3");
    assert_eq!(pick(&ask, "Neither, use &lt;tiny&gt;"), "Neither, use <tiny>");
    assert_eq!(pick(&decision(&[]), "1"), "1");
}

#[test]
fn an_action_is_done_by_saying_so() {
    for yes in ["done", "Done.", "DONE!", ":white_check_mark:", "✅"] {
        assert!(says_done(yes), "{}", yes);
    }
    for no in ["not done", "later", "done?", ""] {
        assert!(!says_done(no), "{}", no);
    }
}

/// Every text a card shows, block by block, one per line.
fn shown(card: &Card) -> String {
    let mut lines = Vec::new();
    for block in &card.blocks {
        if let Some(text) = block["text"]["text"].as_str() {
            lines.push(text.to_string());
        }
        for item in block["fields"].as_array().into_iter().chain(block["elements"].as_array()).flatten() {
            lines.push(item["text"].as_str().unwrap_or_default().to_string());
        }
    }
    lines.join("\n")
}

fn from(session: &str) -> Origin<'_> {
    Origin { session, effort: Some("Clock & more") }
}

#[test]
fn a_card_links_the_addresses_it_carries() {
    let mut ask = decision(&[]);
    ask.kind = AskKind::Approval;
    ask.title = "Deploy api 10.1.869 (https://github.com/acme/ingester/pull/967)".into();
    ask.context = Some("Diff: https://github.com/acme/api/compare/10.1.860...10.1.869.".into());
    ask.command = Some("mdep release api --evidence https://github.com/acme/ingester/pull/967 --ticket https://acme.atlassian.net/browse/WEB-9441".into());
    ask.reference = Some("https://github.com/acme/api/pull/12".into());
    let text = shown(&open_card(&ask, from("s"), OWNER, true, None));
    assert!(text.contains("Diff: <https://github.com/acme/api/compare/10.1.860...10.1.869|acme/api 10.1.860…10.1.869>."), "{}", text);
    assert!(text.contains("*Ref*\n<https://github.com/acme/api/pull/12|acme/api#12>"), "{}", text);
    assert!(
        text.contains(":link: <https://github.com/acme/ingester/pull/967|acme/ingester#967>  ·  <https://acme.atlassian.net/browse/WEB-9441|WEB-9441 (acme)>\n"),
        "the title's and the command's, each once: {}",
        text
    );
    assert_eq!(text.matches("ingester/pull/967|").count(), 1);
}

#[test]
fn a_decision_shows_its_facts_as_a_table_and_marks_the_option_recommended() {
    let mut ask = decision(&["Paperback first", "Kindle first", "Both at once"]);
    ask.facts = vec![
        asks::Fact { label: "Paperback".into(), value: "$9.99, royalty $2.10".into() },
        asks::Fact { label: "Rule".into(), value: "Print proof before <any> launch".into() },
    ];
    ask.context = Some("## Why now\n- **Proof** arrived today".into());
    ask.recommendation = Some(asks::Recommendation { choice: "Both at once".into(), why: Some("The proof passed, and our rule launches formats together.".into()) });
    let card = open_card(&ask, from("s"), OWNER, true, None);
    let facts = &card.blocks[2];
    assert_eq!(facts["fields"][0]["text"], "*Paperback*\n$9.99, royalty $2.10");
    assert_eq!(facts["fields"][1]["text"], "*Rule*\nPrint proof before &lt;any&gt; launch", "escaped: an agent's text mentions no one");
    let text = shown(&card);
    assert!(text.contains("*Why now*\n• *Proof* arrived today\n"), "the context's Markdown as Slack's: {}", text);
    assert!(text.contains(":star: *Recommended: 3. Both at once*\nThe proof passed, and our rule launches formats together.\n*1.* Paperback first\n*2.* Kindle first\n:star: *3.* Both at once\n"), "{}", text);
    let buttons: Vec<&serde_json::Value> = card.blocks.iter().filter(|b| b["type"] == "actions").flat_map(|b| b["elements"].as_array().unwrap()).collect();
    assert_eq!(buttons.iter().map(|b| b["style"].as_str().unwrap_or("")).collect::<Vec<_>>(), ["", "", "primary"], "the recommended option's button stands out");
    assert_eq!(card.over_limits(), None);
    let closed = closed_card(Some(&Ask { answer: Some("Kindle first".into()), status: AskStatus::Done, ..ask.clone() }), AskKind::Decision, None, from("s"), OWNER, None);
    let text = shown(&closed);
    assert!(text.contains(":white_check_mark: *2.* Kindle first\n:star: *3.* Both at once"), "the answer is checked, the recommendation still starred: {}", text);
}

#[test]
fn a_context_folds_on_the_text_slack_shows_on_the_card_and_in_its_thread() {
    let mut ask = decision(&["Yes", "No"]);
    // Over FOLD_CHARS as written, under it once its bold is Slack's.
    let bold = "**x** ".repeat(70);
    ask.context = Some(format!("Intro.\n\n{}", bold.trim_end()));
    assert!(ask.context.as_ref().unwrap().chars().count() > FOLD_CHARS);
    let text = shown(&open_card(&ask, from("s"), OWNER, true, None));
    assert!(!text.contains("this thread_"), "the card shows it whole: {}", text);
    assert_eq!(context_reply(&ask), None, "so nothing goes to the thread");
    // Over it in both: the card promises the thread, and the thread has it.
    ask.context = Some(format!("Intro.\n\n{}", "word ".repeat(100)));
    let text = shown(&open_card(&ask, from("s"), OWNER, true, None));
    assert!(text.contains("_More on its way to this thread_"), "{}", text);
    assert!(context_reply(&ask).is_some());
}

#[test]
fn a_recommendation_without_options_is_the_answer_in_words() {
    let mut ask = decision(&[]);
    ask.recommendation = Some(asks::Recommendation { choice: "Use the blue cover".into(), why: None });
    let text = shown(&open_card(&ask, from("s"), OWNER, true, None));
    assert!(text.contains(":star: *Recommended: Use the blue cover*\n"), "{}", text);
}

#[test]
fn an_address_the_context_cut_off_is_still_linked_under_the_item() {
    let mut ask = decision(&[]);
    ask.kind = AskKind::Approval;
    ask.command = Some("deploy --evidence https://github.com/acme/api/pull/7".into());
    ask.context = Some(format!("{} https://github.com/acme/api/pull/7", "word ".repeat(500)));
    let text = shown(&open_card(&ask, from("s"), OWNER, true, None));
    assert!(text.contains(":link: <https://github.com/acme/api/pull/7|acme/api#7>"), "{}", text);
}

#[test]
fn a_card_names_the_session_and_cannot_mention_anyone_else() {
    let mut ask = decision(&["Small", "<!channel> Large"]);
    ask.context = Some("Fonts & sizes".into());
    let card = open_card(&ask, from("clock <work>"), OWNER, false, None);
    assert_eq!(card.blocks[0], serde_json::json!({"type": "header", "text": {"type": "plain_text", "text": "Which font?", "emoji": true}}));
    let text = shown(&card);
    assert!(text.starts_with("Which font?\n*Decision*  ·  clock &lt;work&gt;  ·  _Clock &amp; more_  ·  raised <!date^"), "{}", text);
    assert!(text.contains("\nFonts &amp; sizes\n*1.* Small\n*2.* &lt;!channel&gt; Large\n"), "{}", text);
    assert!(text.ends_with(&format!("<@{}> reply in this thread to answer, with a number to pick that option. Your first reply is the answer.", OWNER)));
    assert!(card.text.starts_with("Decision from clock &lt;work&gt;: Which font?. "), "{}", card.text);
    assert!(card.text.contains(&format!("<@{}>", OWNER)), "the plain text carries the mention");

    let mut action = decision(&[]);
    action.kind = AskKind::Action;
    action.command = Some("twapp install-gui ```x```".into());
    action.after = Some("the build".into());
    let text = shown(&open_card(&action, from("s"), OWNER, false, None));
    assert!(text.contains("\n```twapp install-gui '''x'''```\n*After*\nthe build\n"), "{}", text);
    assert!(text.ends_with("For you at your Mac; nothing to answer here."));
}

fn actions(card: &Card) -> Vec<(String, String)> {
    card.blocks
        .iter()
        .filter(|b| b["type"] == "actions")
        .flat_map(|b| b["elements"].as_array().unwrap().iter())
        .map(|e| (e["action_id"].as_str().unwrap().to_string(), e["text"]["text"].as_str().unwrap().to_string()))
        .collect()
}

#[test]
fn a_card_carries_buttons_that_answer_it_while_the_listener_takes_clicks() {
    let ask = decision(&["Small", "Large"]);
    let card = open_card(&ask, from("s"), OWNER, true, None);
    assert_eq!(actions(&card), vec![("twapp_pick_1".to_string(), "1. Small".to_string()), ("twapp_pick_2".to_string(), "2. Large".to_string())]);
    assert!(shown(&card).ends_with("pick an option, or reply in this thread (a number picks that option). The first answer counts."));
    assert!(actions(&open_card(&ask, from("s"), OWNER, false, None)).is_empty());
    assert!(actions(&open_card(&decision(&[]), from("s"), OWNER, true, None)).is_empty(), "a decision without options is answered in the thread");

    let mut action = decision(&[]);
    action.kind = AskKind::Action;
    let card = open_card(&action, from("s"), OWNER, true, None);
    assert!(actions(&card).is_empty(), "an action is done at the Mac");

    let options: Vec<String> = (1..=35).map(|i| format!("option {}", i)).collect();
    let many = decision(&options.iter().map(String::as_str).collect::<Vec<_>>());
    let card = open_card(&many, from("s"), OWNER, true, None);
    let blocks: Vec<&serde_json::Value> = card.blocks.iter().filter(|b| b["type"] == "actions").collect();
    assert_eq!(blocks.iter().map(|b| b["elements"].as_array().unwrap().len()).collect::<Vec<_>>(), vec![25, 5]);
    assert_eq!(card.over_limits(), None);
    let mut long = decision(&["x"]);
    long.options[0] = "y".repeat(500);
    let card = open_card(&long, from("s"), OWNER, true, None);
    assert_eq!(actions(&card)[0].1.chars().count(), 75, "a button's label is cut to Block Kit's 75");
    assert_eq!(card.over_limits(), None);
    assert_ne!(blocks[0]["block_id"], blocks[1]["block_id"]);

    let values: Vec<String> = open_card(&ask, from("s"), OWNER, true, None).blocks.iter().filter(|b| b["type"] == "actions").flat_map(|b| b["elements"].as_array().unwrap().iter()).map(|e| e["value"].as_str().unwrap().to_string()).collect();
    assert_eq!(values, vec![option_key("Small"), option_key("Large")], "a button's value names its option");
    assert_eq!(clicked(&ask, "twapp_pick_2", &option_key("Large")).as_deref(), Some("Large"));
    assert_eq!(clicked(&ask, "twapp_pick_2", &option_key("Small")), None, "the option at that place is not the one the button showed");
    for nothing in ["twapp_pick_0", "twapp_pick_3", "twapp_pick_x", "twapp_done", "other"] {
        assert_eq!(clicked(&ask, nothing, &option_key("Small")), None, "{}", nothing);
    }
    assert_eq!(clicked(&action, "twapp_done", "done").as_deref(), Some(""));
    assert_eq!(clicked(&action, "twapp_pick_1", &option_key("Small")), None);
}

#[test]
fn reads_the_clicks_slck_lists_and_refuses_any_other_line() {
    let clicks = parse_clicks(&fixture("clicks.txt")).unwrap();
    assert_eq!(clicks.len(), 4);
    assert_eq!(
        clicks[1],
        Click { at: "1790000510.000700".into(), channel: "C0TEST0001".into(), message: "1790000000.000001".into(), user: OWNER.into(), action: "twapp_pick_2".into(), value: "2".into() }
    );
    assert_eq!(clicks[2].value, "done ¦ now");
    assert_eq!(clicks[3].value, "");
    assert!(parse_clicks("").unwrap().is_empty());
    // As slck 3.2.94 prints it, an empty value leaving a trailing space.
    let real = parse_clicks(&fixture("clicks-real.txt")).unwrap();
    assert_eq!(real.iter().map(|c| (c.action.as_str(), c.value.as_str())).collect::<Vec<_>>(), vec![("twapp_pick_2", "2"), ("twapp_done", "done ¦ now"), ("other", "")]);
    let header = "ACTION_TS | CHANNEL | MESSAGE_TS | USER_ID | ACTION_ID | VALUE\n";
    for bad in ["1 | C0TEST0001 | 1.1 | U0OWNER001 | a | b", "1.1 | x | 1.1 | U0OWNER001 | a | b", "1.1 | C0TEST0001 | 1.1 | - | a | b", "1.1 | C0TEST0001 | 1.1 | U0OWNER001 | a b | c", "1.1 | C0TEST0001"] {
        assert!(parse_clicks(&format!("{}{}\n", header, bad)).is_err(), "{}", bad);
    }
    assert!(parse_clicks("Error: unknown command \"clicks\"\n").is_err());
}

#[test]
fn a_failed_call_says_what_slck_said_without_its_usage() {
    let printed = "Error: the listener is not running; start it with `slck watch listen`\nUsage:\n  slck watch clicks [flags]\n\nFlags:\n      --channel string   Only clicks in this channel id\n";
    assert_eq!(failure(printed), "Error: the listener is not running; start it with `slck watch listen`");
    assert_eq!(failure("  something else\nbroke  "), "something else\nbroke");
}

#[test]
fn the_owners_click_answers_and_anyone_elses_is_passed_over() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    assert_eq!(actions(&slack.cards.borrow()[&post.ts]).len(), 2, "posted with buttons");

    let click = |at: &str, user: &str, action: &str, option: &str| Click { at: at.into(), channel: "C0TEST0001".into(), message: post.ts.clone(), user: user.into(), action: action.into(), value: option_key(option) };
    *slack.clicks.borrow_mut() = Some(vec![
        click("1790000100.000001", "U0OTHER001", "twapp_pick_1", "Small"),
        click("1790000200.000001", OWNER, "twapp_pick_2", "Large"),
        click("1790000300.000001", OWNER, "twapp_pick_1", "Small"),
    ]);
    world.host.waits.set(true);
    engine.tick(&world.host, chrono::Utc::now());
    let answered = world.ask(&ask.id);
    assert_eq!(answered.answer.as_deref(), Some("Large"), "the owner's first click counts");
    assert_eq!(answered.source.as_deref(), Some(format!("slack:{} {}", OWNER, post.permalink.clone().unwrap()).as_str()));
    let state = world.state();
    assert_eq!(state.posts[0].clicks_seen.as_deref(), Some("1790000200.000001"));
    let card = &slack.cards.borrow()[&post.ts];
    assert!(actions(card).is_empty(), "the closed card has no buttons");
    assert!(shown(card).contains(":white_check_mark: *2.* Large"));
    assert!(!slack.calls.borrow().iter().any(|c| c.starts_with("reply")), "the card itself shows a click's answer");
    assert_eq!(world.host.sent.borrow().len(), 1);
    let log = std::fs::read_to_string(world.dir.join("state/slack.log")).unwrap();
    assert!(log.contains("ignored a click on twapp_pick_1 by U0OTHER001"), "{}", log);
    assert!(log.contains("route studio: buttons on"), "{}", log);
}

#[test]
fn a_click_on_a_card_showing_older_options_answers_nothing() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();

    // The session changes the options; before the card is edited, the
    // owner presses "1. Small" on it.
    world.add(AskKind::Decision, "Which font?", &["Large", "Huge"]);
    let click = |at: &str, action: &str, option: &str| Click { at: at.into(), channel: "C0TEST0001".into(), message: post.ts.clone(), user: OWNER.into(), action: action.into(), value: option_key(option) };
    *slack.clicks.borrow_mut() = Some(vec![click("1790000100.000001", "twapp_pick_1", "Small")]);
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open(), "Large is not recorded for a press on Small");
    assert!(shown(&slack.cards.borrow()[&post.ts]).contains("*1.* Large"), "the card shows the options now");
    let log = std::fs::read_to_string(world.dir.join("state/slack.log")).unwrap();
    assert!(log.contains("ignored a click on twapp_pick_1 by U0OWNER001"), "{}", log);

    *slack.clicks.borrow_mut() = Some(vec![click("1790000100.000001", "twapp_pick_1", "Small"), click("1790000200.000001", "twapp_pick_1", "Large")]);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Large"));
}

#[test]
fn without_a_listener_cards_have_no_buttons_and_threads_still_answer() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &["Small"]);
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    assert!(actions(&slack.cards.borrow()[&post.ts]).is_empty());
    assert!(world.state().routes["studio"].error.is_none(), "no listener is not a failing route");

    // The listener starts: the card gains its button.
    *slack.clicks.borrow_mut() = Some(Vec::new());
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(actions(&slack.cards.borrow()[&post.ts]), vec![("twapp_pick_1".to_string(), "1. Small".to_string())]);
    let log = std::fs::read_to_string(world.dir.join("state/slack.log")).unwrap();
    assert!(log.contains("route studio: buttons off: slck watch clicks exited with 1: the listener is not running"), "{}", log);
}

#[test]
fn a_click_that_cannot_be_recorded_is_taken_again() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Install the build?", &["Yes"]);
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    let done = |at: &str, user: &str| Click { at: at.into(), channel: "C0TEST0001".into(), message: post.ts.clone(), user: user.into(), action: "twapp_pick_1".into(), value: option_key("Yes") };
    *slack.clicks.borrow_mut() = Some(vec![done("1790000100.000001", "U0OTHER001"), done("1790000200.000001", OWNER)]);
    let session = Path::new(&world.session);
    std::fs::set_permissions(session, std::fs::Permissions::from_mode(0o500)).unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    std::fs::set_permissions(session, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(world.state().posts[0].clicks_seen.as_deref(), Some("1790000100.000001"), "past the click passed over, not the one that failed");
    assert!(world.state().posts[0].error.is_some());
    engine.tick(&world.host, chrono::Utc::now());
    assert!(!world.ask(&ask.id).is_open());
    assert_eq!(world.state().posts[0].clicks_seen.as_deref(), Some("1790000200.000001"));
    let log = std::fs::read_to_string(world.dir.join("state/slack.log")).unwrap();
    assert_eq!(log.matches("ignored a click").count(), 1, "{}", log);
}

#[test]
fn a_card_keeps_within_block_kits_limits() {
    let long = "&".repeat(5000);
    let options: Vec<String> = (1..=35).map(|i| format!("option {}", i)).collect();
    let mut ask = decision(&options.iter().map(String::as_str).collect::<Vec<_>>());
    ask.title = "t".repeat(400);
    ask.context = Some(long.clone());
    ask.options[0] = long.clone();
    let card = open_card(&ask, from("s"), OWNER, false, None);
    assert_eq!(card.blocks[0]["text"]["text"].as_str().unwrap().chars().count(), HEADER_CHARS);
    let sections: Vec<&serde_json::Value> = card.blocks.iter().filter(|b| b["fields"].is_array()).collect();
    assert_eq!(sections.len(), OPTION_SECTIONS);
    for section in &sections {
        let fields = section["fields"].as_array().unwrap();
        assert!(fields.len() <= FIELDS_PER_SECTION);
        assert!(fields.iter().all(|f| f["text"].as_str().unwrap().chars().count() <= FIELD_CHARS));
    }
    assert!(sections[2]["fields"][9]["text"].as_str().unwrap().ends_with("_and 5 more_"));
    let context = card.blocks[2]["text"]["text"].as_str().unwrap();
    assert!(context.chars().count() <= SECTION_CHARS && context.ends_with("&amp;..."), "an escape is never cut in half: {}", &context[context.len() - 12..]);
    assert!(card.blocks.len() < 50);
    assert_eq!(card.over_limits(), None);
}

#[test]
fn an_answered_option_at_the_length_limit_stays_within_it() {
    // An option just short of a field's length, then marked as the answer
    // and numbered: the mark and number come out of its own room.
    let near = "x".repeat(FIELD_CHARS - 8);
    let last = "z".repeat(FIELD_CHARS - 8);
    let options: Vec<String> = (1..=130)
        .map(|i| match i {
            12 => near.clone(),
            30 => last.clone(),
            _ => format!("option {}", i),
        })
        .collect();
    let mut ask = decision(&options.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(open_card(&ask, from("s"), OWNER, false, None).over_limits(), None);
    ask.close(AskStatus::Done, Some(&near), "slack");
    let card = closed_card(Some(&ask), ask.kind, None, from("s"), OWNER, None);
    assert_eq!(card.over_limits(), None);
    let fields: Vec<&str> = card.blocks.iter().filter_map(|b| b["fields"].as_array()).flatten().map(|f| f["text"].as_str().unwrap()).collect();
    assert!(fields[11].starts_with(":white_check_mark: *12.* xxx"));
    assert!(fields[29].starts_with("*30.* zzz") && fields[29].ends_with("\n_and 100 more_"), "{}", &fields[29][fields[29].len() - 20..]);

    let over = Card { text: "t".into(), blocks: vec![serde_json::json!({"type": "section", "fields": [{"type": "mrkdwn", "text": "y".repeat(FIELD_CHARS + 1)}]})] };
    assert_eq!(over.over_limits().as_deref(), Some("a field of 2001 characters"));
    let plain = over.plain();
    assert_eq!(plain.blocks.len(), 1);
    assert_eq!(plain.blocks[0]["text"]["text"], "t");
    assert_eq!(plain.over_limits(), None);
}

#[test]
fn a_card_slack_refuses_is_shown_as_text_and_its_route_carries_on() {
    let world = World::new();
    let slack = FakeSlack::default();
    slack.refuse_cards.set(true);
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    assert_eq!(state.posts.len(), 1, "posted as text");
    assert!(state.routes["studio"].error.is_none(), "a refused card is not the route's failure");
    let ts = state.posts[0].ts.clone();
    let shown = slack.cards.borrow()[&ts].clone();
    assert_eq!(shown.blocks.len(), 1);
    assert!(shown.text.starts_with("Decision from clock work: Which font?"), "{}", shown.text);
    assert_eq!(shown.blocks[0]["text"]["text"].as_str(), Some(shown.text.as_str()));

    // The card meant is kept as shown: no edit on the next pass.
    let calls = slack.calls.borrow().len();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(!slack.calls.borrow()[calls..].iter().any(|c| c.starts_with("update")));

    // Closed in the window: the closed card is refused too, and shown as text.
    asks::update(Path::new(&world.session), &ask.id, |a| {
        a.close(AskStatus::Done, Some("Large"), "user");
        Ok(())
    })
    .unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    assert!(state.posts[0].closed);
    assert!(state.routes["studio"].error.is_none());
    assert!(slack.cards.borrow()[&ts].text.contains("Answer: Large"), "{}", slack.cards.borrow()[&ts].text);
    let log = std::fs::read_to_string(world.dir.join("state/slack.log")).unwrap();
    assert!(log.contains(&format!("Slack refused the card for decision {} from", ask.id)), "{}", log);
    assert!(log.contains("invalid_blocks; posting it as text") && log.contains("invalid_blocks; showing it as text"), "{}", log);
}

#[test]
fn a_card_keeps_the_session_and_effort_it_was_posted_with() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    assert_eq!(post.from, Some(PostedFrom { session: "clock work".into(), effort: Some("Clock work".into()) }));

    *world.host.effort.borrow_mut() = Some("Clock tower".into());
    let calls = slack.calls.borrow().len();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(!slack.calls.borrow()[calls..].iter().any(|c| c.starts_with("update")), "a changed effort does not edit the card");
    assert!(slack.text(&post.ts).contains("_Clock work_"));
}

#[test]
fn a_closed_card_shows_the_answer_who_gave_it_and_where() {
    let mut ask = decision(&["Small", "Large"]);
    ask.close(AskStatus::Done, Some("Large"), "slack");
    ask.source = Some(format!("slack:{} https://example.slack.com/archives/C0TEST0001/p1790000200000001?thread_ts=1790000000.000001&cid=C0TEST0001", OWNER));
    let card = closed_card(Some(&ask), AskKind::Decision, None, from("s"), OWNER, None);
    let text = shown(&card);
    assert!(text.starts_with(":white_check_mark: Which font?\n"), "{}", text);
    assert!(text.contains("\n*1.* Small\n:white_check_mark: *2.* Large\n*Answer:* Large\nAnswered by <@U0OWNER001> in Slack <!date^"), "{}", text);
    assert!(text.ends_with("|reply>"), "{}", text);
    assert!(card.text.ends_with("Answer: Large"), "{}", card.text);

    ask.source = Some("slack:U0OWNER001 https://example.slack.com/p1|<!channel>".into());
    assert!(!shown(&closed_card(Some(&ask), AskKind::Decision, None, from("s"), OWNER, None)).contains("<!channel>"), "a link that would break out is left out");

    ask.closed_by = Some("user".into());
    assert!(shown(&closed_card(Some(&ask), AskKind::Decision, None, from("s"), OWNER, None)).contains(&format!("Answered by <@{}> in twapp", OWNER)));
    ask.close(AskStatus::Dropped, Some("not needed"), "agent");
    let text = shown(&closed_card(Some(&ask), AskKind::Decision, None, from("s"), OWNER, None));
    assert!(text.starts_with(":heavy_minus_sign: Which font?") && text.contains("*Dropped:* not needed\nDropped in the session"), "{}", text);
    assert!(!text.contains(":white_check_mark: *2.*"), "a dropped decision marks no option");

    let card = closed_card(None, AskKind::Action, Some("Install the build"), from("s"), OWNER, None);
    assert_eq!(shown(&card).lines().next(), Some(":heavy_minus_sign: Install the build"));
    assert!(shown(&card).ends_with("The session removed this action."));
}

// --- The engine, against a fake Slack and window -------------------------------

#[derive(Default)]
struct FakeSlack {
    calls: RefCell<Vec<String>>,
    posted: Cell<u32>,
    cards: RefCell<HashMap<String, Card>>,
    /// Cards posted as replies, with the message each is under.
    threads: RefCell<Vec<(String, Card)>>,
    replies: RefCell<Vec<Reply>>,
    reactions: RefCell<Vec<(String, String)>>,
    fail: RefCell<Option<CallError>>,
    /// Fail only calls starting with this ("reply", "post"...).
    fail_on: RefCell<Option<String>>,
    /// Refuse every card of more than one block, as Slack refuses blocks it
    /// cannot take.
    refuse_cards: Cell<bool>,
    /// Refuse this many cards that show pictures, as Slack refuses a file
    /// it has not finished processing.
    refuse_pictures: Cell<u32>,
    /// Refuse every card showing one of these files, as Slack refuses one
    /// it cannot show.
    refuse_files: RefCell<Vec<String>>,
    /// Put twapp's replies into the thread as this user, the session's name
    /// in another form, as Slack returns an emoji in one.
    posts_as: RefCell<Option<&'static str>>,
    /// What the listener holds; none means no listener runs.
    clicks: RefCell<Option<Vec<Click>>>,
    /// The channel's top-level posts; none means the channel is never read
    /// (a local answer, not one of the calls the tests count).
    channel: RefCell<Option<Vec<Reply>>>,
    /// Reading the channel fails with this.
    fail_history: RefCell<Option<CallError>>,
}

impl FakeSlack {
    fn call(&self, what: String) -> Result<(), CallError> {
        let failing = self.fail_on.borrow().as_ref().is_none_or(|on| what.starts_with(on.as_str()));
        self.calls.borrow_mut().push(what);
        match self.fail.borrow().clone() {
            Some(e) if failing => Err(e),
            _ => Ok(()),
        }
    }
    /// What the message at `ts` shows.
    fn text(&self, ts: &str) -> String {
        self.cards.borrow().get(ts).map(shown).unwrap_or_default()
    }
}

impl Slack for &FakeSlack {
    fn post(&self, to: &Target, card: &Card) -> Result<Posted, CallError> {
        self.call(format!("post {}", to.channel))?;
        if self.refuse_cards.get() && card.blocks.len() > 1 {
            return Err(CallError::Failed("slck messages send exited with 1: Error: invalid_blocks".into()));
        }
        self.posted.set(self.posted.get() + 1);
        let ts = format!("1790000000.{:06}", self.posted.get());
        self.cards.borrow_mut().insert(ts.clone(), card.clone());
        Ok(Posted { permalink: Some(format!("https://example.slack.com/p{}", ts.replace('.', ""))), ts })
    }
    fn post_reply(&self, to: &Target, ts: &str, card: &Card) -> Result<Posted, CallError> {
        self.call(format!("thread {} {}", to.channel, ts))?;
        self.threads.borrow_mut().push((ts.to_string(), card.clone()));
        // After the replies the tests write before it.
        let reply = format!("1790000250.{:06}", self.threads.borrow().len());
        self.cards.borrow_mut().insert(reply.clone(), card.clone());
        Ok(Posted { ts: reply, permalink: Some("https://example.slack.com/whole".into()) })
    }
    fn update(&self, to: &Target, ts: &str, card: &Card) -> Result<(), CallError> {
        self.call(format!("update {} {}", to.channel, ts))?;
        if self.refuse_cards.get() && card.blocks.len() > 1 {
            return Err(CallError::Failed("slck messages update exited with 1: Error: invalid_blocks".into()));
        }
        if card.blocks.iter().any(|b| b["slack_file"]["id"].as_str().is_some_and(|id| self.refuse_files.borrow().iter().any(|f| f == id))) {
            return Err(CallError::Failed("slck messages update exited with 1: Error: invalid_blocks [invalid slack file]".into()));
        }
        if self.refuse_pictures.get() > 0 && card.blocks.iter().any(|b| b["type"] == "image") {
            self.refuse_pictures.set(self.refuse_pictures.get() - 1);
            return Err(CallError::Failed("slck messages update exited with 1: Error: invalid_blocks [invalid slack file]".into()));
        }
        self.cards.borrow_mut().insert(ts.to_string(), card.clone());
        Ok(())
    }
    fn reply(&self, to: &Target, ts: &str, text: &str) -> Result<(), CallError> {
        self.call(format!("reply {} {} {}", to.channel, ts, text))?;
        let Some(user) = *self.posts_as.borrow() else { return Ok(()) };
        let ts = format!("1790005000.{:06}", self.calls.borrow().len());
        self.replies.borrow_mut().push(Reply { ts: ts.clone(), user: user.into(), text: text.replace("clock work", ":clock1: work") });
        Ok(())
    }
    fn attach(&self, to: &Target, ts: &str, files: &[String], comment: &str) -> Result<(), CallError> {
        let names: Vec<String> = files.iter().map(|f| file_name(f)).collect();
        self.call(format!("attach {} {} [{}] {}", to.channel, ts, names.join(" "), comment))
    }
    fn upload(&self, to: &Target, file: &str) -> Result<String, CallError> {
        self.call(format!("upload {} {}", to.channel, file_name(file)))?;
        Ok(format!("F{}", self.calls.borrow().iter().filter(|c| c.starts_with("upload ")).count()))
    }
    fn clicks(&self, _to: &Target, since: &str) -> Result<Vec<Click>, CallError> {
        // A local read: not one of the calls the tests count.
        match &*self.clicks.borrow() {
            Some(clicks) => Ok(clicks.iter().filter(|c| newer(&c.at, since)).cloned().collect()),
            None => Err(CallError::Failed("slck watch clicks exited with 1: the listener is not running".into())),
        }
    }
    fn replies(&self, to: &Target, ts: &str, since: Option<&str>) -> Result<Vec<Reply>, CallError> {
        self.call(format!("replies {} {}", to.channel, ts))?;
        // As Slack does: the parent, then the replies after `since`.
        Ok(self.replies.borrow().iter().filter(|r| r.ts == ts || since.is_none_or(|s| newer(&r.ts, s))).cloned().collect())
    }
    fn history(&self, to: &Target, oldest: &str) -> Result<Vec<Reply>, CallError> {
        let Some(posts) = self.channel.borrow().clone() else { return Ok(Vec::new()) };
        self.call(format!("history {} {}", to.channel, oldest))?;
        if let Some(e) = self.fail_history.borrow().clone() {
            return Err(e);
        }
        Ok(posts.into_iter().filter(|p| newer(&p.ts, oldest)).collect())
    }
    fn reactions(&self, to: &Target, ts: &str) -> Result<Vec<(String, String)>, CallError> {
        self.call(format!("reactions {} {}", to.channel, ts))?;
        Ok(self.reactions.borrow().clone())
    }
    fn permalink(&self, to: &Target, ts: &str) -> Result<String, CallError> {
        self.call(format!("permalink {} {}", to.channel, ts))?;
        Ok(format!("https://example.slack.com/p{}", ts.replace('.', "")))
    }
}

struct FakeHost {
    sessions: Vec<String>,
    effort: RefCell<Option<String>>,
    waits: Cell<bool>,
    ended: Cell<bool>,
    sent: RefCell<Vec<(String, String)>>,
    shown: RefCell<HashMap<String, RouteShown>>,
    signals: RefCell<Signals>,
}

impl Host for FakeHost {
    fn sessions(&self) -> Vec<String> {
        self.sessions.clone()
    }
    fn name(&self, _session: &str) -> String {
        "clock work".into()
    }
    fn effort(&self, _session: &str) -> Option<String> {
        self.effort.borrow().clone()
    }
    fn waits_for_input(&self, _session: &str) -> bool {
        self.waits.get() && !self.ended.get()
    }
    fn runs(&self, _session: &str) -> bool {
        !self.ended.get()
    }
    fn owes(&self, session: &str) -> bool {
        crate::cli::owed::is_codex(Path::new(session))
    }
    fn send(&self, session: &str, text: &str) {
        self.sent.borrow_mut().push((session.to_string(), text.to_string()));
    }
    fn changed(&self) {}
    fn show_routes(&self, routes: HashMap<String, RouteShown>) {
        *self.shown.borrow_mut() = routes;
    }
    fn signals(&self) -> Signals {
        self.signals.borrow().clone()
    }
}

struct World {
    dir: PathBuf,
    session: String,
    host: FakeHost,
}

impl World {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("twapp-slack-{}", uuid::Uuid::new_v4()));
        let session = dir.join("session");
        std::fs::create_dir_all(&session).unwrap();
        let session = session.to_string_lossy().to_string();
        let host = FakeHost {
            sessions: vec![session.clone()],
            effort: RefCell::new(Some("Clock work".into())),
            waits: Cell::new(false),
            ended: Cell::new(false),
            sent: RefCell::default(),
            shown: RefCell::default(),
            signals: RefCell::default(),
        };
        Self { dir, session, host }
    }
    fn engine<'a>(&self, slack: &'a FakeSlack) -> Engine<&'a FakeSlack> {
        Engine::new(vec![route("studio", "C0TEST0001", OWNER)], slack, self.dir.join("state/state.json"))
    }
    fn state(&self) -> State {
        load_state(&self.dir.join("state/state.json"))
    }
    fn add(&self, kind: AskKind, title: &str, options: &[&str]) -> Ask {
        let fields = asks::Fields { options: options.iter().map(|o| o.to_string()).collect(), ..Default::default() };
        asks::add(Path::new(&self.session), kind, title, fields).unwrap().0
    }
    fn ask(&self, id: &str) -> Ask {
        asks::load(Path::new(&self.session)).into_iter().find(|a| a.id == id).unwrap()
    }
    /// A file the session made, with these contents.
    fn file(&self, name: &str, contents: &[u8]) -> String {
        let into = self.dir.join("made");
        std::fs::create_dir_all(&into).unwrap();
        let path = into.join(name);
        std::fs::write(&path, contents).unwrap();
        path.to_string_lossy().to_string()
    }
    /// Attach the files as `add --attach` does: twapp's copies, which it
    /// returns.
    fn attach(&self, id: &str, files: &[&String]) -> Vec<String> {
        let sources: Vec<String> = files.iter().map(|f| f.to_string()).collect();
        let staged = asks::stage(Path::new(&self.session), id, &sources).unwrap();
        self.list(id, &staged);
        staged
    }
    /// Write the item's list of files as is, as anything in the session
    /// directory can.
    fn list(&self, id: &str, files: &[String]) {
        asks::update(Path::new(&self.session), id, |a| {
            a.attachments = files.to_vec();
            Ok(())
        })
        .unwrap();
    }
    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("state/slack.log")).unwrap_or_default()
    }
}

fn route(name: &str, channel: &str, owner: &str) -> SlackRoute {
    SlackRoute {
        name: name.into(),
        workspace: format!("{} space", name),
        profile: name.into(),
        channel: channel.into(),
        channel_name: Some("decisions".into()),
        owner: owner.into(),
        default: false,
        permission_dialogs: false,
        when: SlackWhen::Always,
        away_after: 5,
        efforts: vec!["Clock*".into()],
        repos: vec![],
        directories: vec![],
        names: vec![],
        people: vec![crate::cli::config::SlackPerson { name: "Dana".into(), id: "U0DANA0001".into(), github: None }],
        invalid_people: vec![],
        remind: None,
        requests: None,
        invalid_requests: None,
        follow_ups: Default::default(),
        invalid_follow_ups: None,
    }
}

fn earlier() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now() - chrono::Duration::minutes(1)
}

#[test]
fn posts_each_decision_raised_since_posting_started_once() {
    let world = World::new();
    let before = world.add(AskKind::Decision, "Raised before posting started?", &[]);
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(slack.posted.get(), 0, "an item raised before posting started is not posted");

    let state = world.state();
    let decision = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    world.add(AskKind::Action, "Sign in at the Mac", &[]);
    world.add(AskKind::Followup, "Tidy the fonts", &[]);
    assert!(state.routes.contains_key("studio"));
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    let posts = world.state().posts;
    assert_eq!(posts.iter().map(|p| p.ask.as_str()).collect::<Vec<_>>(), vec![decision.id.as_str()], "an action stays in the window");
    assert!(!posts.iter().any(|p| p.ask == before.id));
    assert!(slack.text(&posts[0].ts).contains("*1.* Small\n*2.* Large"));
}

#[test]
fn the_owners_reply_is_recorded_acknowledged_and_sent_to_the_session_once_it_waits() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    let ts = world.state().posts[0].ts.clone();

    *slack.replies.borrow_mut() = vec![
        Reply { ts: ts.clone(), user: "U0BOT00001".into(), text: "the question".into() },
        Reply { ts: "1790000100.000001".into(), user: "U0OTHER001".into(), text: "1".into() },
        Reply { ts: "1790000200.000001".into(), user: OWNER.into(), text: "2".into() },
    ];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());

    let answered = world.ask(&ask.id);
    assert_eq!((answered.status, answered.answer.as_deref(), answered.closed_by.as_deref()), (AskStatus::Done, Some("Large"), Some("slack")));
    assert_eq!(answered.source.as_deref(), Some("slack:U0OWNER001 https://example.slack.com/p1790000200000001?thread_ts=1790000000.000001&cid=C0TEST0001"));
    assert!(slack.calls.borrow().contains(&format!("reply C0TEST0001 {} Recorded for clock work. Replies after this reach it too.", ts)));
    assert!(slack.text(&ts).contains("*Answer:* Large\nAnswered by <@U0OWNER001> in Slack"), "{}", slack.text(&ts));
    assert!(world.host.sent.borrow().is_empty(), "nothing is sent while the session works");

    world.host.waits.set(true);
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    let sent = world.host.sent.borrow().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].1,
        "Decision on: Which font?\nMy answer: Large\n\n(From slack:U0OWNER001 https://example.slack.com/p1790000200000001?thread_ts=1790000000.000001&cid=C0TEST0001; recorded with `twapp decision`; carry on with it.)"
    );
    let post = &world.state().posts[0];
    assert!(post.finished());

    let calls = slack.calls.borrow().len();
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now() + LATE_FOR + chrono::Duration::minutes(1));
    assert_eq!(slack.calls.borrow().len(), calls, "an item answered two days ago is not read again");
}

#[test]
fn an_answer_the_sessions_wait_takes_is_not_sent_again() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let taken = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    let left = world.add(AskKind::Decision, "Which colour?", &["Red", "Blue"]);
    let ended = world.add(AskKind::Decision, "Which size?", &["S", "M"]);
    engine.tick(&world.host, chrono::Utc::now());
    let session = Path::new(&world.session);
    // Two waits run (this process stands for them); the third's has ended.
    let mut finished = std::process::Command::new("true").spawn().unwrap();
    finished.wait().unwrap();
    for (ask, pid) in [(&taken, std::process::id()), (&left, std::process::id()), (&ended, finished.id())] {
        asks::update(session, &ask.id, |a| {
            a.waiter = Some(pid);
            Ok(())
        })
        .unwrap();
    }
    *slack.replies.borrow_mut() = vec![Reply { ts: "1790000200.000001".into(), user: OWNER.into(), text: "2".into() }];
    world.host.waits.set(true);
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!([&taken, &left, &ended].iter().all(|a| !world.ask(&a.id).is_open()));
    let sent = world.host.sent.borrow().clone();
    assert_eq!(sent.len(), 1, "a running wait gets the first chance; an ended one does not hold it");
    assert!(sent[0].1.starts_with("Decision on: Which size?\nMy answer: M"), "{}", sent[0].1);

    // The first wait takes its answer. The second never does, so the
    // window sends that one once `WAIT_FIRST` has passed.
    asks::update(session, &taken.id, |a| {
        a.delivered_at = Some(chrono::Utc::now().to_rfc3339());
        a.waiter = None;
        Ok(())
    })
    .unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.host.sent.borrow().len(), 1);
    engine.tick(&world.host, chrono::Utc::now() + chrono::TimeDelta::seconds(11));
    let sent = world.host.sent.borrow().clone();
    assert_eq!(sent.len(), 2);
    assert!(sent[1].1.starts_with("Decision on: Which colour?\nMy answer: Blue"), "{}", sent[1].1);
    assert!(world.state().posts.iter().all(|p| p.deliver.is_none()));
    let log = std::fs::read_to_string(world.dir.join("state/slack.log")).unwrap();
    assert!(log.contains(&format!("decision {} in {}: the session's wait took the answer", taken.id, world.session)), "{}", log);
}

#[test]
fn an_answer_for_a_codex_session_is_owed_until_its_conversation_shows_it() {
    use crate::cli::owed;
    let world = World::new();
    std::fs::copy(owed::codex_session().join(".twapp-session.json"), Path::new(&world.session).join(".twapp-session.json")).unwrap();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which size?", &["S", "M"]);
    engine.tick(&world.host, chrono::Utc::now());
    asks::update(Path::new(&world.session), &ask.id, |a| {
        a.waiter = Some(std::process::id());
        Ok(())
    })
    .unwrap();
    *slack.replies.borrow_mut() = vec![Reply { ts: "1790000200.000001".into(), user: OWNER.into(), text: "2".into() }];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    let list = owed::load(Path::new(&world.session)).unwrap();
    assert_eq!(list.len(), 1, "owed though a wait runs and the session is busy");
    assert!(list[0].text.starts_with("Decision on: Which size?\nMy answer: M"), "{}", list[0].text);
    assert!(world.ask(&ask.id).delivered_at.is_none());
    assert!(world.host.sent.borrow().is_empty(), "not pasted as well");

    // The wait prints the same message and owes no second one.
    let mut printed = String::new();
    asks::wait(Path::new(&world.session), &ask.id, None, |t| {
        printed = t.to_string();
        Ok(())
    })
    .unwrap();
    assert_eq!(printed, list[0].message());
    owed::settle(Path::new(&world.session), &[list[0].id.clone()]).unwrap();
    assert!(world.ask(&ask.id).delivered_at.is_some());
}

/// The first bytes of a PNG, which is all `asks::media_kind` reads.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The first bytes of an MP4, which is all `asks::media_kind` reads.
const MP4: &[u8] = b"\x00\x00\x00\x18ftypmp42";
/// A WebP, which Slack does not show in an image block.
const WEBP: &[u8] = b"RIFF\x10\x00\x00\x00WEBPVP8 ";

/// The ids of the pictures the card shows, with their titles.
fn card_pictures(card: &Card) -> Vec<String> {
    card.blocks.iter().filter(|b| b["type"] == "image").map(|b| format!("{} {}", b["slack_file"]["id"].as_str().unwrap(), b["title"]["text"].as_str().unwrap())).collect()
}

#[test]
fn an_items_pictures_show_on_its_card_and_other_files_go_into_its_thread() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let art = world.file("mardi-gras.gif", b"GIF89a frame one");
    let alt = world.file("alt.png", &[PNG, b"one"].concat());
    let still = world.file("still.webp", WEBP);
    let teaser = world.file("teaser.mp4", MP4);
    let ask = world.add(AskKind::Decision, "Approve the Mardi Gras art?", &["Yes", "Redo it"]);
    world.attach(&ask.id, &[&art, &alt, &still, &teaser]);
    engine.tick(&world.host, chrono::Utc::now());
    let ts = world.state().posts[0].ts.clone();
    let card = || slack.cards.borrow().get(&ts).cloned().unwrap();
    assert_eq!(card_pictures(&card()), vec!["F1 mardi-gras.gif"], "a picture is on the card the pass it is uploaded");
    assert!(slack.text(&ts).contains(":hourglass_flowing_sand: Being uploaded: alt.png, still.webp, teaser.mp4"), "{}", slack.text(&ts));
    for _ in 0..3 {
        engine.tick(&world.host, chrono::Utc::now());
    }
    assert_eq!(card_pictures(&card()), vec!["F1 mardi-gras.gif", "F2 alt.png"]);
    let text = slack.text(&ts);
    assert!(text.contains(":paperclip: In the thread: still.webp, teaser.mp4"), "a WebP and a video go into the thread: {}", text);
    assert!(!text.contains("mardi-gras.gif,") && !text.contains("Being uploaded"), "{}", text);
    let uploads = || slack.calls.borrow().iter().filter(|c| c.starts_with("upload ") || c.starts_with("attach ")).cloned().collect::<Vec<_>>();
    assert_eq!(
        uploads(),
        vec![
            "upload C0TEST0001 mardi-gras.gif".to_string(),
            "upload C0TEST0001 alt.png".to_string(),
            format!("attach C0TEST0001 {} [still.webp] File for this decision: still.webp", ts),
            format!("attach C0TEST0001 {} [teaser.mp4] File for this decision: teaser.mp4", ts),
        ],
        "one file per pass, pictures first"
    );
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(uploads().len(), 4, "uploaded once");

    // The session changes the art and attaches it again: only that picture
    // goes up again, and the card shows the new one in its place. A copy
    // gone before its upload, and a file that is no picture, are each noted
    // once and never uploaded. So are two paths written into the list by
    // hand: a key outside twapp's copies, and a copy made for another item.
    world.file("mardi-gras.gif", b"GIF89a frame one, then two");
    let gone = world.file("gone.png", PNG);
    let notes = world.file("notes.txt", b"plain text");
    let mut list = world.attach(&ask.id, &[&art, &alt, &still, &teaser, &gone, &notes]);
    std::fs::remove_file(&list[4]).unwrap();
    let key = world.dir.join("id_ed25519");
    std::fs::write(&key, "-----BEGIN OPENSSH PRIVATE KEY-----").unwrap();
    list.push(key.to_string_lossy().to_string());
    let poster = world.file("poster.png", PNG);
    list.extend(asks::stage(Path::new(&world.session), "0ther1d", &[poster]).unwrap());
    world.list(&ask.id, &list);
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(uploads()[4], "upload C0TEST0001 mardi-gras.gif");
    assert_eq!(uploads().len(), 5);
    assert_eq!(card_pictures(&card()), vec!["F3 mardi-gras.gif", "F2 alt.png"]);
    assert_eq!(world.state().posts[0].pictures.len(), 2, "the old upload of the art is no longer kept");
    let log = world.log();
    assert_eq!(log.matches("the file is gone").count(), 1, "{}", log);
    assert_eq!(log.matches("not a copy twapp made when this item was added").count(), 2, "{}", log);
    assert!(log.contains(&format!("cannot attach {} to decision {} from {}: not a copy", key.display(), ask.id, world.session)), "{}", log);
    assert_eq!(log.matches("notes.txt to decision").count(), 1, "{}", log);
    assert!(log.contains("not a picture (PNG, JPEG, GIF, WebP) or a video"), "{}", log);
    assert!(slack.text(&ts).contains(":warning: Not uploaded, see them in the twapp window: gone.png, notes.txt, id_ed25519, poster.png"), "{}", slack.text(&ts));

    // Answered: nothing more is uploaded, and the answered card, which is
    // final, keeps the pictures it showed.
    *slack.replies.borrow_mut() = vec![Reply { ts: "1790000200.000001".into(), user: OWNER.into(), text: "1".into() }];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(!world.ask(&ask.id).is_open());
    world.file("alt.png", &[PNG, b"redrawn"].concat());
    world.attach(&ask.id, &[&art, &alt]);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(uploads().len(), 5);
    assert_eq!(card_pictures(&card()), vec!["F3 mardi-gras.gif", "F2 alt.png"], "{}", slack.text(&ts));
    assert!(slack.text(&ts).contains("*Answer:* Yes"));
}

#[test]
fn a_failed_upload_waits_to_be_tried_again_and_the_route_carries_on() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let shot = world.file("screenshot.png", PNG);
    let ask = world.add(AskKind::Decision, "Is the new layout right?", &[]);
    world.attach(&ask.id, &[&shot]);
    *slack.fail_on.borrow_mut() = Some("upload".into());
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck files upload exited with 1: Error: get upload URL: missing_scope".into()));
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    assert_eq!(state.posts.len(), 1, "the card is posted all the same");
    assert_eq!(state.posts[0].attach_error.as_deref(), Some("uploading screenshot.png: slck files upload exited with 1: Error: get upload URL: missing_scope"));
    assert!(state.posts[0].pictures.is_empty());
    assert!(state.routes["studio"].error.is_none(), "an upload never fails the route");
    assert!(world.log().contains("trying again in 10 minutes"), "{}", world.log());
    let ts = state.posts[0].ts.clone();
    assert!(slack.text(&ts).contains(":warning: Not uploaded, see them in the twapp window: screenshot.png"), "{}", slack.text(&ts));

    // Another item on the route is still posted, and the upload waits.
    let other = world.add(AskKind::Decision, "Ship it?", &["Yes", "No"]);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.state().posts.len(), 2);
    assert_eq!(slack.calls.borrow().iter().filter(|c| c.starts_with("upload ")).count(), 1);

    *slack.fail.borrow_mut() = None;
    engine.attach_failed.clear();
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    assert_eq!(slack.calls.borrow().iter().filter(|c| c.starts_with("upload ")).count(), 2);
    assert_eq!((post.attach_error, post.pictures.len()), (None, 1));
    assert_eq!(card_pictures(&slack.cards.borrow()[&ts]), vec!["F2 screenshot.png"]);
    assert!(!slack.text(&ts).contains("screenshot.png"), "on the card, so not listed: {}", slack.text(&ts));

    // A failure whose files are then gone leaves no error behind.
    let flow = world.file("flow.png", PNG);
    let copies = world.attach(&other.id, &[&flow]);
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck files upload exited with 1: Error: ratelimited".into()));
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.state().posts[1].attach_error.is_some());
    std::fs::remove_file(&copies[0]).unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.state().posts[1].attach_error, None, "nothing is left to upload");
    assert_eq!(world.log().matches("flow.png to decision").count(), 1, "{}", world.log());
}

#[test]
fn pictures_slack_will_not_show_on_the_card_go_into_the_thread() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let art = world.file("lantern.gif", b"GIF89a lantern");
    let ask = world.add(AskKind::Decision, "Approve the lantern?", &["Yes", "No"]);
    world.attach(&ask.id, &[&art]);

    // Refused twice (a file still being processed): the card goes without
    // the picture, and the next pass shows it.
    slack.refuse_pictures.set(2);
    engine.tick(&world.host, chrono::Utc::now());
    let ts = world.state().posts[0].ts.clone();
    let card = || slack.cards.borrow().get(&ts).cloned().unwrap();
    assert!(card_pictures(&card()).is_empty());
    assert!(engine.urgent, "the first refusal brings the next pass forward");
    engine.tick(&world.host, chrono::Utc::now());
    assert!(card_pictures(&card()).is_empty());
    assert!(!engine.urgent, "only the first");
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(card_pictures(&card()), vec!["F1 lantern.gif"]);
    assert_eq!(world.log().matches("the card shows without them until the next pass").count(), 2, "{}", world.log());

    // A second picture Slack refuses every time: the card keeps showing the
    // first meanwhile, and after three passes the second goes into the
    // thread, even across a new engine (the window restarted, or the routes
    // changed).
    let gate = world.file("gate.png", PNG);
    world.attach(&ask.id, &[&art, &gate]);
    slack.refuse_files.borrow_mut().push("F2".into());
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(card_pictures(&card()), vec!["F1 lantern.gif"], "never a card without the picture it showed");
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.state().posts[0].picture_refusals, 2, "one refusal a pass, from the pass that uploads it, kept on the post");
    let mut engine = world.engine(&slack);
    for _ in 0..4 {
        engine.tick(&world.host, chrono::Utc::now());
    }
    let post = world.state().posts[0].clone();
    assert_eq!((post.pictures.len(), post.not_on_card.len(), post.shown_pictures.clone()), (1, 1, vec!["F1".to_string()]), "{:?}", post);
    assert_eq!(card_pictures(&card()), vec!["F1 lantern.gif"], "the picture it showed stays on the card");
    assert!(slack.calls.borrow().iter().any(|c| c == &format!("attach C0TEST0001 {} [gate.png] File for this decision: gate.png", ts)), "{:?}", slack.calls.borrow());
    assert!(slack.text(&ts).contains(":paperclip: In the thread: gate.png"), "{}", slack.text(&ts));
    assert!(world.log().contains("Slack refused 1 of the pictures on the card for decision"), "{}", world.log());

    // The picture shown before goes bad (its file deleted in Slack), and the
    // card next changes: it goes without the picture, then the picture goes
    // into the thread, and the card is not sent again on every pass.
    slack.refuse_files.borrow_mut().push("F1".into());
    asks::update(Path::new(&world.session), &ask.id, |a| {
        a.context = Some("Now with a brass handle".into());
        Ok(())
    })
    .unwrap();
    for _ in 0..4 {
        engine.tick(&world.host, chrono::Utc::now());
    }
    let post = world.state().posts[0].clone();
    assert!(post.pictures.is_empty() && post.not_on_card.len() == 2, "{:?}", post);
    let updates = || slack.calls.borrow().iter().filter(|c| c.starts_with("update ")).count();
    let before = updates();
    for _ in 0..3 {
        engine.tick(&world.host, chrono::Utc::now());
    }
    assert_eq!(updates(), before, "the loop ends");
}

#[test]
fn a_card_refused_for_another_reason_keeps_its_pictures() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let art = world.file("lantern.gif", b"GIF89a lantern");
    let ask = world.add(AskKind::Decision, "Approve the lantern?", &["Yes", "No"]);
    world.attach(&ask.id, &[&art]);
    slack.refuse_cards.set(true);
    for _ in 0..5 {
        engine.tick(&world.host, chrono::Utc::now());
    }
    let post = world.state().posts[0].clone();
    assert_eq!((post.picture_refusals, post.not_on_card.len(), post.pictures.len()), (0, 0, 1), "{:?}", post);
    assert!(world.log().contains("showing it as text"), "{}", world.log());
}

#[test]
fn a_picture_whose_upload_keeps_failing_goes_into_the_thread() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let art = world.file("lantern.gif", b"GIF89a lantern");
    let ask = world.add(AskKind::Decision, "Approve the lantern?", &["Yes", "No"]);
    world.attach(&ask.id, &[&art]);
    *slack.fail_on.borrow_mut() = Some("upload".into());
    *slack.fail.borrow_mut() = Some(CallError::Hung("slck files upload did not finish within 60s".into()));
    for _ in 0..3 {
        engine.attach_failed.clear();
        engine.tick(&world.host, chrono::Utc::now());
    }
    let uploads = || slack.calls.borrow().iter().filter(|c| c.starts_with("upload ")).count();
    assert_eq!(uploads(), 3, "each try may leave a copy shown nowhere, so they are bounded");
    let post = world.state().posts[0].clone();
    assert_eq!((post.not_on_card.len(), post.picture_failures), (1, 0));
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(uploads(), 3);
    assert!(slack.calls.borrow().iter().any(|c| c == &format!("attach C0TEST0001 {} [lantern.gif] File for this decision: lantern.gif", post.ts)));
    assert!(world.log().contains("3 failed uploads in a row, so lantern.gif goes into the thread"), "{}", world.log());
}

#[test]
fn the_file_id_is_read_from_what_slck_files_upload_prints() {
    for (out, want) in [
        ("ID: F0POSTER1\nName: poster.png\nSize: 14 B\n", Some("F0POSTER1")),
        ("Uploading poster.png\n  ID:   F0POSTER1  \n", Some("F0POSTER1")),
        ("ID: \nName: poster.png\n", None),
        ("ID: F0 POSTER\n", None),
        ("File uploaded to channel C1\n", None),
        ("", None),
    ] {
        match (parse_upload_id(out), want) {
            (Ok(id), Some(want)) => assert_eq!(id, want, "{:?}", out),
            (Err(e), None) => assert!(e.message().contains(NO_UPLOAD_ID) && matches!(e, CallError::Failed(_)), "{:?}: {}", out, e.message()),
            (got, want) => panic!("{:?}: got {:?}, want {:?}", out, got.map_err(|e| e.message().to_string()), want),
        }
    }
}

#[test]
fn with_an_slck_that_cannot_upload_alone_pictures_go_into_the_thread() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let art = world.file("lantern.gif", b"GIF89a lantern");
    let ask = world.add(AskKind::Decision, "Approve the lantern?", &["Yes", "No"]);
    world.attach(&ask.id, &[&art]);
    *slack.fail_on.borrow_mut() = Some("upload".into());
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck files upload exited with 1: Error: unknown command \"upload\" for \"slck files\"".into()));
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    assert_eq!(post.attach_error, None, "not an error to retry");
    assert!(slack.calls.borrow().iter().any(|c| c == &format!("attach C0TEST0001 {} [lantern.gif] File for this decision: lantern.gif", post.ts)));
    assert!(world.log().contains("slck cannot upload a picture for the card"), "{}", world.log());
}

#[test]
fn a_picture_already_in_the_thread_is_shown_on_the_card_too() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let art = world.file("paris.gif", b"GIF89a paris");
    let ask = world.add(AskKind::Decision, "Approve Paris?", &["Yes", "No"]);
    let copies = world.attach(&ask.id, &[&art]);
    // As a release that uploaded every file into the thread left it.
    *slack.fail_on.borrow_mut() = Some("upload".into());
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck files upload exited with 1: Error: unknown command \"upload\" for \"slck files\"".into()));
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    let mut state = world.state();
    assert_eq!(state.posts[0].attached, vec![attachment_key(&copies[0]).unwrap()]);
    state.posts[0].not_on_card.clear();
    save_state(&world.dir.join("state/state.json"), &state).unwrap();
    *slack.fail.borrow_mut() = None;
    engine.tick(&world.host, chrono::Utc::now());
    let ts = state.posts[0].ts.clone();
    assert_eq!(card_pictures(&slack.cards.borrow()[&ts]), vec!["F2 paris.gif"]);
    assert!(!slack.text(&ts).contains("In the thread"), "{}", slack.text(&ts));
}

#[test]
fn an_upload_that_may_have_finished_is_not_made_again_until_resumed() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let clip = world.file("layout.mp4", MP4);
    let ask = world.add(AskKind::Decision, "Is the new layout right?", &[]);
    world.attach(&ask.id, &[&clip]);
    *slack.fail_on.borrow_mut() = Some("attach".into());
    *slack.fail.borrow_mut() = Some(CallError::Hung("slck messages send did not finish within 61s".into()));
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    assert_eq!((post.attaching.len(), post.attached.len(), post.attach_error), (1, 0, None));
    assert!(
        slack.text(&post.ts).contains(":grey_question: May be in the thread (the upload did not confirm; `twapp slack resume` sends it again): layout.mp4"),
        "{}",
        slack.text(&post.ts)
    );
    *slack.fail.borrow_mut() = None;
    engine.tick(&world.host, chrono::Utc::now());
    let attaches = || slack.calls.borrow().iter().filter(|c| c.starts_with("attach ")).count();
    assert_eq!(attaches(), 1);

    // The window quit during an upload: the record made before the call
    // keeps it from being made again.
    let second = world.file("second.mp4", &[MP4, b"two"].concat());
    let copies = world.attach(&ask.id, &[&clip, &second]);
    let mut state = world.state();
    state.posts[0].attaching.push(attachment_key(&copies[1]).unwrap());
    save_state(&world.dir.join("state/state.json"), &state).unwrap();
    let mut restarted = world.engine(&slack);
    restarted.tick(&world.host, chrono::Utc::now());
    assert_eq!(attaches(), 1);
    assert!(slack.text(&post.ts).contains("sends it again): layout.mp4, second.mp4"), "{}", slack.text(&post.ts));

    // `twapp slack resume` sends both again, one per pass.
    world.resume("studio");
    restarted.tick(&world.host, chrono::Utc::now());
    restarted.tick(&world.host, chrono::Utc::now());
    assert_eq!(attaches(), 3);
    let post = world.state().posts[0].clone();
    assert_eq!((post.attaching.len(), post.attached.len()), (0, 2));
    assert!(slack.text(&post.ts).contains(":paperclip: In the thread: layout.mp4, second.mp4"), "{}", slack.text(&post.ts));
}

#[test]
fn an_action_posted_earlier_is_done_by_the_owners_check_mark_only() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Approve the build", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    // As a release that posted actions left it.
    asks::update(Path::new(&world.session), &ask.id, |a| {
        a.kind = AskKind::Action;
        Ok(())
    })
    .unwrap();
    let mut state = world.state();
    state.posts[0].kind = AskKind::Action;
    engine.save(&state).unwrap();

    *slack.reactions.borrow_mut() = vec![("white_check_mark".into(), "U0OTHER001".into())];
    *slack.replies.borrow_mut() = vec![Reply { ts: "1790000100.000001".into(), user: OWNER.into(), text: "on it".into() }];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open(), "another person's check mark and a reply that is not done leave it open");

    slack.replies.borrow_mut().clear();
    *slack.reactions.borrow_mut() = vec![("heavy_check_mark".into(), OWNER.into())];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    let done = world.ask(&ask.id);
    assert_eq!((done.status, done.closed_by.as_deref()), (AskStatus::Done, Some("slack")));
    assert_eq!(done.source.as_deref(), Some("slack:U0OWNER001 https://example.slack.com/p1790000000000001"));
}

#[test]
fn the_message_follows_an_item_answered_changed_or_removed_elsewhere() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let first = world.add(AskKind::Decision, "Which font?", &["Small"]);
    let second = world.add(AskKind::Decision, "Which colour?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    let posts = world.state().posts;

    world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    asks::update(Path::new(&world.session), &second.id, |a| {
        a.close(AskStatus::Done, Some("Red"), "user");
        Ok(())
    })
    .unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(slack.text(&posts[0].ts).contains("*2.* Large"), "a changed item's message is updated");
    assert!(slack.text(&posts[1].ts).contains("*Answer:* Red\nAnswered by <@U0OWNER001> in twapp"), "{}", slack.text(&posts[1].ts));
    assert!(world.state().posts[1].finished());
    assert!(!slack.calls.borrow().iter().any(|c| c.starts_with("reply")), "an answer given elsewhere is not acknowledged in the thread");

    asks::remove(Path::new(&world.session), &first.id).unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    let removed = slack.text(&posts[0].ts);
    assert!(removed.starts_with(":heavy_minus_sign: Which font?\n*Decision*  ·  clock work") && removed.ends_with("The session removed this decision."), "{}", removed);
}

impl World {
    /// What `twapp slack resume --route <route>` leaves for the window.
    fn resume(&self, route: &str) {
        std::fs::write(self.dir.join("state/resume.json"), format!("[\"{}\"]", route)).unwrap();
    }
}

#[test]
fn a_send_that_hung_stops_the_route_and_is_not_made_again_until_resumed() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &[]);
    *slack.fail.borrow_mut() = Some(CallError::Hung("slck messages send did not answer".into()));
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    let error = state.routes["studio"].error.clone().unwrap();
    assert!(error.stopped);
    assert!(error.message.contains("may be in the channel already"), "{}", error.message);
    assert_eq!(state.sending.len(), 1, "the send is kept as not confirmed");
    assert_eq!(world.host.shown.borrow()[&world.session].state, "stopped");

    *slack.fail.borrow_mut() = None;
    let calls = slack.calls.borrow().len();
    engine.retry_at.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(slack.calls.borrow().len(), calls, "no call while stopped");

    world.resume("studio");
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    assert_eq!((state.posts.len(), state.sending.len()), (1, 0));
    assert!(state.routes["studio"].error.is_none());
    assert_eq!(world.host.shown.borrow()[&world.session].state, "ok");
}

#[test]
fn twapp_slack_resume_asks_the_window_which_starts_the_route_again() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &[]);
    *slack.fail.borrow_mut() = Some(CallError::Hung("slck messages send did not answer".into()));
    engine.tick(&world.host, chrono::Utc::now());
    assert!(engine.retry_at.contains_key("studio"));
    *slack.fail.borrow_mut() = None;

    request_resume_at(&engine.state_path, &["studio".to_string()]).unwrap();
    request_resume_at(&engine.state_path, &["studio".to_string()]).unwrap();
    assert_eq!(std::fs::read_to_string(world.dir.join("state/resume.json")).unwrap(), r#"["studio"]"#);
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    assert!(state.routes["studio"].error.is_none());
    assert_eq!((state.posts.len(), state.sending.len()), (1, 0));
    assert!(!world.dir.join("state/resume.json").exists(), "a request is taken once");

    std::fs::write(world.dir.join("state/resume.json"), "studio").unwrap();
    assert!(take_resume(&engine.state_path).is_empty());
    let log = std::fs::read_to_string(world.dir.join("state/slack.log")).unwrap();
    assert!(log.contains("ignored a resume request that does not parse"), "{}", log);
}

#[test]
fn an_answer_that_cannot_be_recorded_is_read_again() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    let ts = world.state().posts[0].ts.clone();
    *slack.replies.borrow_mut() = vec![Reply { ts: "1790000200.000001".into(), user: OWNER.into(), text: "2".into() }];
    let session = Path::new(&world.session);
    std::fs::set_permissions(session, std::fs::Permissions::from_mode(0o500)).unwrap();
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    std::fs::set_permissions(session, std::fs::Permissions::from_mode(0o700)).unwrap();
    let state = world.state();
    assert_eq!(state.posts[0].seen.as_deref(), Some(ts.as_str()), "the reply is not passed over");
    assert!(state.posts[0].error.as_deref().is_some_and(|e| e.contains("recording the answer")), "{:?}", state.posts[0].error);
    assert!(state.routes["studio"].error.is_none() && !engine.retry_at.contains_key("studio"), "the route carries on");
    assert_eq!(world.host.shown.borrow()[&world.session].state, "ok");
    assert!(world.ask(&ask.id).is_open());

    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Large"));
    assert!(world.state().posts[0].error.is_none());
}

#[test]
fn a_send_left_unconfirmed_by_an_earlier_window_stops_its_route() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &[]);
    let mut state = world.state();
    state.sending.push(Sending { session: world.session.clone(), ask: ask.id.clone(), route: "studio".into(), at: earlier().to_rfc3339() });
    save_state(&engine.state_path, &state).unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(slack.posted.get(), 0);
    assert!(world.state().routes["studio"].error.as_ref().is_some_and(|e| e.stopped));
}

#[test]
fn passing_failures_are_retried_and_lasting_ones_stop_after_three() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &[]);
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages send exited with 1: dial tcp: no such host".into()));
    for count in 1..=5 {
        engine.retry_at.clear();
        engine.tick(&world.host, chrono::Utc::now());
        let error = world.state().routes["studio"].error.clone().unwrap();
        assert_eq!((error.count, error.stopped), (count, false));
    }
    assert_eq!(world.host.shown.borrow()[&world.session].state, "failing");
    assert!(world.state().sending.is_empty(), "a send that failed is not left unconfirmed");

    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages send exited with 1: not_in_channel".into()));
    let mut state = world.state();
    state.routes.get_mut("studio").unwrap().error = None;
    save_state(&engine.state_path, &state).unwrap();
    for count in 1..=3 {
        engine.retry_at.clear();
        engine.tick(&world.host, chrono::Utc::now());
        let error = world.state().routes["studio"].error.clone().unwrap();
        assert_eq!((error.count, error.stopped), (count, count == 3));
    }
    assert_eq!(backoff(1), Duration::from_secs(60));
    assert_eq!(backoff(3), Duration::from_secs(240));
    assert_eq!(backoff(40), Duration::from_secs(1800));
}

#[test]
fn a_failed_call_leaves_the_owners_reply_to_be_read_again() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    let ts = world.state().posts[0].ts.clone();
    *slack.replies.borrow_mut() = vec![
        Reply { ts: ts.clone(), user: "U0BOT00001".into(), text: "the question".into() },
        Reply { ts: "1790000100.000001".into(), user: OWNER.into(), text: " ".into() },
        Reply { ts: "1790000200.000001".into(), user: OWNER.into(), text: "2".into() },
    ];
    // The thread read fails: nothing is marked seen.
    *slack.fail_on.borrow_mut() = Some("replies".into());
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages thread exited with 1: ratelimited".into()));
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.state().posts[0].seen.as_deref(), Some(ts.as_str()));

    // The acknowledgement fails: the answer is recorded once and the
    // thread is told on a later pass.
    *slack.fail_on.borrow_mut() = Some("reply".into());
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages send exited with 1: ratelimited".into()));
    engine.polled.clear();
    engine.retry_at.clear();
    engine.tick(&world.host, chrono::Utc::now());
    let answered = world.ask(&ask.id);
    assert_eq!(answered.answer.as_deref(), Some("Large"), "a blank reply is passed over");
    assert!(world.state().posts[0].acknowledge);

    *slack.fail.borrow_mut() = None;
    engine.retry_at.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(!world.state().posts[0].acknowledge);
    assert_eq!(slack.calls.borrow().iter().filter(|c| c.starts_with("reply") && c.contains("Recorded for")).count(), 2, "one failed, one made");
}

#[test]
fn a_post_that_cannot_be_followed_is_dropped_after_a_week() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    engine.routes[0].owner = "U0SOMEONE1".into();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.state().posts[0].stuck_since.is_some());
    engine.tick(&world.host, chrono::Utc::now() + chrono::Duration::days(8));
    assert!(world.state().posts.is_empty());
}

#[test]
fn the_state_is_private_and_a_file_that_does_not_parse_is_moved_aside() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let mode = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(world.dir.join("state/state.json")), 0o600);
    assert_eq!(mode(world.dir.join("state")), 0o700);

    std::fs::write(world.dir.join("state/state.json"), "{ not json").unwrap();
    assert!(read_state(&world.dir.join("state/state.json")).is_err());
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.state().routes.contains_key("studio"));
    let aside = std::fs::read_dir(world.dir.join("state")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("state.json.bad-"));
    assert!(aside);
    assert_eq!(mode(world.dir.join("state/slack.log")), 0o600);
}

#[test]
fn a_reply_link_is_made_from_its_threads() {
    let mut post = Post {
        session: "s".into(),
        ask: "a".into(),
        kind: AskKind::Decision,
        route: "r".into(),
        profile: "p".into(),
        channel: "C0TEST0001".into(),
        owner: OWNER.into(),
        ts: "1790000000.000100".into(),
        permalink: Some("https://example.slack.com/archives/C0TEST0001/p1790000000000100".into()),
        posted_at: String::new(),
        shown: String::new(),
        seen: None,
        closed: false,
        closed_at: None,
        answered_at: None,
        acknowledge: false,
        deliver: None,
        clicks_seen: None,
        error: None,
        title: None,
        from: None,
        stuck_since: None,
        attached: Vec::new(),
        attaching: Vec::new(),
        attach_error: None,
        pictures: Default::default(),
        not_on_card: Vec::new(),
        shown_pictures: Vec::new(),
        picture_refusals: 0,
        picture_failures: 0,
            taken: false,
            whole: None,
            whole_context: None,
            thread: None,
            late: Vec::new(),
            gone: false,
        asked: Vec::new(),
        reminders: 0,
        reminded_at: None,
        reminded: Vec::new(),
        held: None,
    };
    assert_eq!(
        reply_link(&post, "1790000005.000200").as_deref(),
        Some("https://example.slack.com/archives/C0TEST0001/p1790000005000200?thread_ts=1790000000.000100&cid=C0TEST0001")
    );
    // A card posted in another's thread: its own link carries a query, and
    // its replies are in the root's thread.
    let threaded = Post {
        ts: "1790000003.000300".into(),
        thread: Some("1790000000.000100".into()),
        permalink: Some("https://example.slack.com/archives/C0TEST0001/p1790000003000300?thread_ts=1790000000.000100&cid=C0TEST0001".into()),
        ..post.clone()
    };
    assert_eq!(
        reply_link(&threaded, "1790000005.000200").as_deref(),
        Some("https://example.slack.com/archives/C0TEST0001/p1790000005000200?thread_ts=1790000000.000100&cid=C0TEST0001")
    );
    post.permalink = None;
    assert_eq!(reply_link(&post, "1790000005.000200"), None);
}

#[test]
fn new_settings_start_calls_again_from_then() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let mut state = world.state();
    state.routes.get_mut("studio").unwrap().error = Some(CallFailure { at: "2026-12-11T12:00:00Z".into(), message: "hung".into(), count: 1, stopped: true, hung: false });
    save_state(&engine.state_path, &state).unwrap();
    world.add(AskKind::Decision, "Raised before the change?", &[]);
    engine.routes[0].channel = "C0TEST0002".into();
    engine.tick(&world.host, chrono::Utc::now());
    let raised = world.add(AskKind::Decision, "Which font?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    assert!(state.routes["studio"].error.is_none());
    assert_eq!(state.posts.iter().map(|p| (p.ask.as_str(), p.channel.as_str())).collect::<Vec<_>>(), vec![(raised.id.as_str(), "C0TEST0002")]);
}

#[test]
fn a_session_without_a_route_posts_nothing_and_is_shown_none() {
    let world = World::new();
    *world.host.effort.borrow_mut() = Some("Other work".into());
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(slack.posted.get(), 0);
    assert_eq!(world.host.shown.borrow().get(&world.session).map(|r| r.state.as_str()), Some("none"));

    let mut personal = route("personal", "C0TEST0009", "U0PERSON01");
    personal.efforts.clear();
    personal.default = true;
    engine.routes.push(personal);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.host.shown.borrow().get(&world.session).and_then(|r| r.label.as_deref()), Some("personal space #decisions"));
    assert_eq!(slack.posted.get(), 0, "an item raised before its route appeared is not posted");
}

#[test]
fn an_answer_counts_only_from_the_owner_of_the_route_it_was_posted_on() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    let mut personal = route("personal", "C0TEST0009", "U0PERSON01");
    personal.efforts.clear();
    personal.default = true;
    engine.routes.push(personal);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.state().posts[0].route, "studio");
    assert!(slack.calls.borrow().contains(&"post C0TEST0001".to_string()));

    *slack.replies.borrow_mut() = vec![Reply { ts: "1790000100.000001".into(), user: "U0PERSON01".into(), text: "yes".into() }];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open(), "the owner of another route does not answer it");

    // A post whose route changed is no longer read.
    engine.routes[0].owner = "U0PERSON01".into();
    engine.polled.clear();
    let calls = slack.calls.borrow().len();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(!slack.calls.borrow()[calls..].iter().any(|c| c.starts_with("replies")));
    assert!(world.ask(&ask.id).is_open());
}

#[test]
fn an_item_that_names_a_route_goes_there_and_is_answered_by_its_owner() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    let mut personal = route("personal", "C0TEST0009", "U0PERSON01");
    personal.efforts.clear();
    engine.routes.push(personal);
    engine.tick(&world.host, earlier());
    let own = world.add(AskKind::Decision, "Which font?", &[]);
    let other = world.add(AskKind::Decision, "Which cover for the other brand?", &["Blue", "Red"]);
    asks::update(Path::new(&world.session), &other.id, |a| {
        a.route = Some("personal".into());
        Ok(())
    })
    .unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    let route_of = |id: &str| state.posts.iter().find(|p| p.ask == id).map(|p| p.route.clone());
    assert_eq!(route_of(&own.id).as_deref(), Some("studio"), "the session's route for the rest");
    assert_eq!(route_of(&other.id).as_deref(), Some("personal"));
    assert!(slack.calls.borrow().contains(&"post C0TEST0009".to_string()));
    let shown = world.host.shown.borrow().get(&world.session).cloned().unwrap();
    assert_eq!(shown.route.as_deref(), Some("studio"));
    assert_eq!(shown.labels.get(&other.id).map(String::as_str), Some("personal space #decisions"), "the window says where it went");
    assert!(!shown.labels.contains_key(&own.id));

    // The session's route owner does not answer it; the named route's does.
    *slack.replies.borrow_mut() = vec![Reply { ts: "1790000100.000001".into(), user: OWNER.into(), text: "1".into() }];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&other.id).is_open());
    *slack.replies.borrow_mut() = vec![Reply { ts: "1790000100.000002".into(), user: "U0PERSON01".into(), text: "2".into() }];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.ask(&other.id).answer.as_deref(), Some("Red"));

    // A route it names that config.yaml no longer has: posted nowhere, not
    // on the session's route, and the window says why.
    let lost = world.add(AskKind::Decision, "Which colour for the gone brand?", &["Blue", "Red"]);
    asks::update(Path::new(&world.session), &lost.id, |a| {
        a.route = Some("gone".into());
        Ok(())
    })
    .unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(!world.state().posts.iter().any(|p| p.ask == lost.id), "not posted to the session's route instead");
    let shown = world.host.shown.borrow().get(&world.session).cloned().unwrap();
    assert_eq!(shown.missing.get(&lost.id).map(String::as_str), Some("gone"));
    engine.tick(&world.host, chrono::Utc::now());
    let log = std::fs::read_to_string(log_path_for(&engine.state_path)).unwrap_or_default();
    assert_eq!(log.matches("names route gone").count(), 1, "logged once: {}", log);
}

#[test]
fn a_hung_route_leaves_the_others_running() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    let mut personal = route("personal", "C0TEST0009", "U0PERSON01");
    personal.efforts.clear();
    personal.default = true;
    engine.routes.push(personal);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &[]);
    *slack.fail.borrow_mut() = Some(CallError::Hung("slck messages send did not answer".into()));
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    assert!(state.routes["studio"].error.as_ref().is_some_and(|e| e.stopped));
    assert!(state.routes["personal"].error.is_none());
}

#[test]
fn routes_match_by_effort_name_directory_or_repository_then_default() {
    let mut studio = route("studio", "C1", "U1");
    studio.efforts = vec!["Brand*".into()];
    studio.names = vec!["*pixel*".into()];
    studio.directories = vec!["/work/studio*".into()];
    studio.repos = vec!["owner/app".into(), "tool-cli".into()];
    let mut personal = route("personal", "C2", "U2");
    personal.efforts.clear();
    let facts = |dir: &'static str, name: &'static str, effort: Option<&'static str>, repos: &'static [String]| SessionFacts { dir, name, effort, repos, pinned: None };
    let none: &[String] = &[];
    let routes = vec![studio.clone(), personal.clone()];
    let name_of = |f: &SessionFacts| route_for(&routes, f).map(|r| r.name.clone());
    assert_eq!(name_of(&facts("/x", "y", Some("brand launch"), none)), Some("studio".into()));
    assert_eq!(name_of(&facts("/x", "Pixel art", None, none)), Some("studio".into()));
    assert_eq!(name_of(&facts("/work/studio-site", "y", None, none)), Some("studio".into()));
    let repos: &'static [String] = Box::leak(Box::new(["other/tool-cli".to_string()]));
    assert_eq!(name_of(&facts("/x", "y", None, repos)), Some("studio".into()));
    let repos: &'static [String] = Box::leak(Box::new(["other/app".to_string()]));
    assert_eq!(name_of(&facts("/x", "y", None, repos)), None, "a pattern with an owner matches that owner only");
    personal.default = true;
    let routes = vec![studio, personal];
    assert_eq!(route_for(&routes, &facts("/x", "y", None, none)).map(|r| r.name.as_str()), Some("personal"));
    assert!(also_matching(&routes, &facts("/x", "y", None, none), &routes[1]).is_empty(), "a default route catches, it does not match");
}

#[test]
fn a_session_matching_two_routes_shows_the_other() {
    let mut a = route("a", "C1", "U1");
    a.names = vec!["*clock*".into()];
    let mut b = route("b", "C2", "U2");
    b.efforts = vec!["Clock*".into()];
    let routes = vec![a, b];
    let facts = SessionFacts { dir: "/x", name: "clock work", effort: Some("Clock work"), repos: &[], pinned: None };
    assert_eq!(route_for(&routes, &facts).map(|r| r.name.as_str()), Some("a"), "the first in config.yaml wins");
    assert_eq!(also_matching(&routes, &facts, &routes[0]), vec!["b".to_string()]);

    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.routes = routes;
    engine.tick(&world.host, chrono::Utc::now());
    let shown = world.host.shown.borrow()[&world.session].clone();
    assert_eq!((shown.route.as_deref(), shown.also.clone()), (Some("a"), vec!["b".to_string()]));
    let log = std::fs::read_to_string(world.dir.join("state/slack.log")).unwrap();
    assert!(log.contains("matches routes a and b; posting to a"), "{}", log);
}

#[test]
fn a_session_pinned_to_a_route_goes_there_whatever_else_it_matches() {
    let mut a = route("a", "C1", "U1");
    a.names = vec!["*clock*".into()];
    let b = route("b", "C2", "U2");
    let routes = vec![a, b];
    let pinned = SessionFacts { dir: "/x", name: "clock work", effort: None, repos: &[], pinned: Some("b") };
    assert_eq!(route_for(&routes, &pinned).map(|r| r.name.as_str()), Some("b"));
    assert!(also_matching(&routes, &pinned, &routes[1]).is_empty(), "a pin is no overlap to show");
    let gone = SessionFacts { pinned: Some("removed"), ..pinned };
    assert_eq!(route_for(&routes, &gone).map(|r| r.name.as_str()), Some("a"), "a pin to a route no longer configured counts as none");
}

#[test]
fn wildcards_match_any_run_and_ignore_case() {
    assert!(wildcard("*pixoo*", "The Pixoo panel"));
    assert!(wildcard("a*c", "abbbc"));
    assert!(wildcard("*", ""));
    assert!(!wildcard("a*c", "abd"));
    assert!(!wildcard("abc", "abcd"));
}

#[test]
fn reads_the_repositories_in_a_session_directory_and_its_worktrees() {
    let dir = std::env::temp_dir().join(format!("twapp-slack-repos-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join(".git/config"), "[core]\n\turl = nope\n[remote \"origin\"]\n\turl = git@github.com:owner/app.git\n[remote \"fork\"]\n\turl = https://github.com/someone/app\n").unwrap();
    std::fs::create_dir_all(dir.join(".git/worktrees/wt")).unwrap();
    std::fs::write(dir.join(".git/worktrees/wt/commondir"), "../..\n").unwrap();
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    std::fs::write(dir.join("wt/.git"), format!("gitdir: {}\n", dir.join(".git/worktrees/wt").display())).unwrap();
    std::fs::create_dir_all(dir.join("other/.git")).unwrap();
    std::fs::write(dir.join("other/.git/config"), "[remote \"origin\"]\n\turl = ssh://git@example.com/team/tool-cli/\n").unwrap();
    let mut repos = repos_of(&dir);
    repos.sort();
    assert_eq!(repos, vec!["owner/app", "someone/app", "team/tool-cli"]);
    assert_eq!(repos_of(&dir.join("wt")), vec!["owner/app", "someone/app"]);
}

#[test]
fn ts_order_keeps_the_microseconds() {
    assert!(newer("1790000000.000002", "1790000000.000001"));
    assert!(!newer("1790000000.000001", "1790000000.000001"));
    assert!(newer("1790000001.000000", "1790000000.999999"));
}

/// One real round trip through slck, to check that what it prints still
/// parses: posts a message, reads its thread, its reactions and its
/// permalink, replies in the thread and edits the message. Run by hand with
/// TWAPP_SLACK_PROFILE and TWAPP_SLACK_CHANNEL set to a channel meant for it.
#[test]
#[ignore]
fn slck_round_trip() {
    let to = Target {
        profile: std::env::var("TWAPP_SLACK_PROFILE").expect("TWAPP_SLACK_PROFILE"),
        channel: std::env::var("TWAPP_SLACK_CHANNEL").expect("TWAPP_SLACK_CHANNEL"),
    };
    // A card as twapp posts it, so Slack checks its blocks.
    let mut ask = Ask {
        id: "check0001".into(),
        kind: AskKind::Decision,
        title: "twapp check of its Slack calls".into(),
        context: Some("Posting, reading and editing a card. Nothing to answer.".into()),
        options: vec!["Small".into(), "Large".into()],
        command: None,
        after: None,
        reference: None,
        attachments: Vec::new(),
        facts: Vec::new(),
        recommendation: None,
        route: None,
        status: AskStatus::Open,
        created_at: chrono::Utc::now().to_rfc3339(),
        updated_at: None,
        closed_at: None,
        answer: None,
        closed_by: None,
        source: None,
        waiter: None,
        delivered_at: None,
        cwd: None,
        expires_at: None,
        dialog: false,
        result: None,
        stages: Vec::new(),
        later_replies: Vec::new(),
        stands_at: None,
        asked: Vec::new(),
        answered_by: None,
        on_github: None,
        size: None,
    };
    let from = Origin { session: "twapp check", effort: Some("Slack cards") };
    let owner = std::env::var("TWAPP_SLACK_OWNER").unwrap_or_else(|_| "U0OWNER001".into());
    let posted = Slck.post(&to, &open_card(&ask, from, &owner, false, None)).unwrap();
    println!("posted {:?}", posted);
    assert!(posted.permalink.as_deref().is_some_and(|l| l.starts_with("https://")));
    let thread = Slck.replies(&to, &posted.ts, None).unwrap();
    println!("thread {:?}", thread);
    assert_eq!(thread.first().map(|r| r.ts.as_str()), Some(posted.ts.as_str()));
    Slck.reply(&to, &posted.ts, "twapp check: a reply in the thread.").unwrap();
    let thread = Slck.replies(&to, &posted.ts, Some(&posted.ts)).unwrap();
    println!("thread since the post {:?}", thread);
    assert!(thread.iter().any(|r| r.ts != posted.ts && r.text.contains("a reply in the thread")));
    println!("reactions {:?}", Slck.reactions(&to, &posted.ts).unwrap());
    let reply = thread.last().unwrap();
    let link = Slck.permalink(&to, &reply.ts).unwrap();
    println!("reply link {}", link);
    ask.close(AskStatus::Done, Some("Large"), "slack");
    ask.source = Some(format!("slack:{} {}", owner, link));
    Slck.update(&to, &posted.ts, &closed_card(Some(&ask), AskKind::Decision, None, from, &owner, None)).unwrap();
}

// --- Approval requests ---------------------------------------------------------

impl World {
    /// An approval request held by this process.
    fn approval(&self, command: &str) -> Ask {
        asks::add_approval(Path::new(&self.session), |id| Ok(Ask {
            id,
            kind: AskKind::Approval,
            title: "Push the tag".into(),
            context: Some("Publishes v1.2.0".into()),
            command: Some(command.into()),
            cwd: Some("/work/app".into()),
            waiter: Some(std::process::id()),
            created_at: chrono::Utc::now().to_rfc3339(),
            expires_at: Some((chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339()),
            ..decision(&[])
        }))
        .unwrap()
    }
    fn change(&self, id: &str, change: impl FnOnce(&mut Ask)) {
        asks::update(Path::new(&self.session), id, |a| {
            change(a);
            Ok(())
        })
        .unwrap();
    }
    fn press(&self, post: &Post, at: &str, user: &str, action: &str, value: &str) -> Click {
        Click { at: at.into(), channel: post.channel.clone(), message: post.ts.clone(), user: user.into(), action: action.into(), value: value.into() }
    }
}

/// The command a card shows, its pieces joined.
fn command_on(card: &Card) -> String {
    card.blocks.iter().filter(|b| b["type"] == "rich_text").map(|b| b["elements"][0]["elements"][0]["text"].as_str().unwrap()).collect::<Vec<_>>().join("\n")
}

#[test]
fn only_the_owners_click_on_the_card_of_this_command_approves_it() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let command = "git push origin v1.2.0 && echo '<done> & ```ok```'";
    let ask = world.approval(command);
    engine.tick(&world.host, chrono::Utc::now());
    assert!(engine.urgent, "the next pass comes soon");
    let post = world.state().posts[0].clone();
    let card = slack.cards.borrow()[&post.ts].clone();
    assert_eq!(command_on(&card), command, "the command as it is, not in Slack's markup");
    assert_eq!(actions(&card), vec![("twapp_approve".to_string(), "Approve".to_string()), ("twapp_deny".to_string(), "Deny".to_string())]);
    assert_eq!(card.over_limits(), None);

    let key = approvals::key(&ask);
    let older = approvals::key(&Ask { command: Some("rm -r build".into()), ..ask.clone() });
    *slack.clicks.borrow_mut() = Some(vec![
        world.press(&post, "1790000100.000001", "U0OTHER001", "twapp_approve", &key),
        world.press(&post, "1790000200.000001", OWNER, "twapp_approve", &older),
        world.press(&post, "1790000300.000001", OWNER, "twapp_done", "done"),
    ]);
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open(), "someone else's click, another command's, and another button approve nothing");

    slack.clicks.borrow_mut().as_mut().unwrap().push(world.press(&post, "1790000400.000001", OWNER, "twapp_approve", &key));
    world.host.waits.set(true);
    engine.tick(&world.host, chrono::Utc::now());
    let approved = world.ask(&ask.id);
    assert_eq!((approved.status, approved.closed_by.as_deref()), (AskStatus::Done, Some("slack")));
    assert!(world.host.sent.borrow().is_empty(), "the process that asked reads it; nothing is pasted");
    assert!(slack.text(&post.ts).contains("It is running."), "{}", slack.text(&post.ts));
    assert!(actions(&slack.cards.borrow()[&post.ts]).is_empty());
    assert!(engine.urgent);

    // What its programs report shows on the same card as it changes.
    let stage = |state: &str, text: &str, url: Option<&str>| asks::Stage { state: state.into(), text: text.into(), url: url.map(str::to_string) };
    world.change(&ask.id, |a| {
        a.stages = vec![
            stage("working", "Release api <2.4.1>", Some("https://ci.example.com/runs/7")),
            stage("done", "Upload", Some("https://files.example.com/a?token=abcdef123456")),
            stage("blocked", "prd gate", Some("http://ci.example.com/gate")),
        ]
    });
    engine.tick(&world.host, chrono::Utc::now());
    let shown = slack.text(&post.ts);
    // A stage that looks like it holds a secret is left out, and only an https link is linked.
    assert!(shown.contains(":large_blue_circle: <https://ci.example.com/runs/7|Release api &lt;2.4.1&gt;>\n:double_vertical_bar: prd gate\n"), "{}", shown);
    assert!(!shown.contains("token="), "{}", shown);
    assert_eq!(world.state().posts.len(), 1, "edited, not posted again");

    world.change(&ask.id, |a| a.result = Some("It ran and succeeded".into()));
    engine.tick(&world.host, chrono::Utc::now());
    assert!(slack.text(&post.ts).contains("*Approved.* It ran and succeeded.\n:large_blue_circle:"), "{}", slack.text(&post.ts));
    assert!(slack.text(&post.ts).contains("prd gate\nApproved by <@U0OWNER001> in Slack"), "{}", slack.text(&post.ts));
    assert!(!engine.urgent && world.state().posts[0].finished());
}

#[test]
fn the_deny_button_denies() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.approval("make release");
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    *slack.clicks.borrow_mut() = Some(vec![world.press(&post, "1790000100.000001", OWNER, "twapp_deny", &approvals::key(&ask))]);
    engine.tick(&world.host, chrono::Utc::now());
    let denied = world.ask(&ask.id);
    assert_eq!((denied.status, denied.closed_by.as_deref()), (AskStatus::Dropped, Some("slack")));
    assert!(slack.text(&post.ts).contains("Denied"), "{}", slack.text(&post.ts));
    assert!(actions(&slack.cards.borrow()[&post.ts]).is_empty());
}

#[test]
fn a_route_a_call_hung_starts_again_once_its_profile_works_elsewhere() {
    let world = World::new();
    let slack = FakeSlack::default();
    let twin = SlackRoute { efforts: vec![], default: true, profile: "studio".into(), ..route("home", "C0TEST0002", OWNER) };
    let mut engine = world.engine(&slack);
    engine.routes.push(twin);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    let hang = |engine: &mut Engine<&FakeSlack>| {
        *slack.fail.borrow_mut() = Some(CallError::Hung("slck messages thread did not answer within 30s".into()));
        engine.polled.clear();
        engine.retry_at.clear();
        engine.tick(&world.host, chrono::Utc::now());
        *slack.fail.borrow_mut() = None;
        world.state().routes["studio"].error.clone().unwrap()
    };
    let error = hang(&mut engine);
    assert!(error.stopped && error.hung);

    let mut state = world.state();
    let works = |name: &str| Calls { ok: [name.to_string()].into(), failed: BTreeSet::new() };
    let now = chrono::DateTime::parse_from_rfc3339(&error.at).unwrap().with_timezone(&chrono::Utc);
    assert!(!engine.restart_hung(&mut state, &works("home"), now), "a call in the same pass may have come first");
    let later = now + chrono::Duration::seconds(20);
    assert!(!engine.restart_hung(&mut state, &Calls::default(), later), "nothing worked since");
    state.sending.push(Sending { session: world.session.clone(), ask: "a".into(), route: "studio".into(), at: later.to_rfc3339() });
    assert!(!engine.restart_hung(&mut state, &works("home"), later), "a send that may have posted waits for the user");
    state.sending.clear();
    assert!(engine.restart_hung(&mut state, &works("home"), later));
    assert_eq!(state.routes["studio"].condition(), "failing");
    assert!(engine.retry_at["studio"] > Instant::now() + BACKOFF / 2, "after a wait");
    save_state(&engine.state_path, &state).unwrap();

    let again = hang(&mut engine);
    assert_eq!((again.count, again.stopped), (2, true), "the next wait is longer");
    let mut often = world.state();
    often.routes.get_mut("studio").unwrap().error.as_mut().unwrap().count = HUNG_TRIES;
    assert!(engine.restart_hung(&mut often, &works("home"), later + chrono::Duration::minutes(9)));
    assert_eq!(often.routes["studio"].condition(), "stopped", "one that keeps hanging stays stopped for the user to see");
    assert!(!engine.restart_hung(&mut often, &works("home"), later + chrono::Duration::minutes(10)), "and is logged once");

    let mut other = world.state();
    engine.routes[1].profile = "other".into();
    assert!(!engine.restart_hung(&mut other, &works("home"), later + chrono::Duration::minutes(9)), "another profile proves nothing");
}

#[test]
fn a_long_context_shows_its_first_paragraph_and_the_whole_in_the_thread() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let context = format!(
        "This is the second and last PR for the release work. It adds the service to the list.\n\nWhat you get: {}\n\nUndoing this takes a revert PR, see https://github.com/acme/api/pull/9.",
        "approving it from the CLI. ".repeat(20)
    );
    let fields = asks::Fields { context: Some(context.clone()), ..Default::default() };
    let ask = asks::add(Path::new(&world.session), AskKind::Decision, "Merge it?", fields).unwrap().0;
    engine.tick(&world.host, chrono::Utc::now());
    let ts = world.state().posts[0].ts.clone();
    let shown = slack.text(&ts);
    assert!(shown.contains("It adds the service to the list.\n_<https://example.slack.com/whole|More in this thread>_"), "{}", shown);
    assert!(!shown.contains("What you get"), "{}", shown);
    let (under, whole) = slack.threads.borrow()[0].clone();
    let thread = whole.blocks.iter().filter_map(|b| b["text"]["text"].as_str()).collect::<Vec<_>>().join("\n");
    assert_eq!(under, ts);
    assert!(thread.contains("What you get") && thread.contains("<https://github.com/acme/api/pull/9|acme/api#9>"), "{}", thread);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(slack.threads.borrow().len(), 1, "posted once");

    // A short context stays whole on the card.
    let short = asks::Fields { context: Some("One line.\n\nAnd another.".into()), ..Default::default() };
    asks::add(Path::new(&world.session), AskKind::Decision, "Ship it?", short).unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    let ts2 = world.state().posts[1].ts.clone();
    assert!(slack.text(&ts2).contains("One line.\n\nAnd another."), "{}", slack.text(&ts2));
    assert_eq!(slack.threads.borrow().len(), 1);
    let _ = ask;
}

#[test]
fn the_whole_of_a_long_context_keeps_every_word_and_nothing_slack_must_not_show() {
    let paragraph = (0..400).map(|i| format!("w{}", i)).collect::<Vec<_>>().join(" ");
    let context = format!("First.\n\n\n\n{}\n\nLast.", paragraph);
    let ask = Ask { context: Some(context.clone()), ..decision(&[]) };
    let reply = context_reply(&ask).unwrap();
    let text = reply.blocks.iter().map(|b| b["text"]["text"].as_str().unwrap().to_string()).collect::<Vec<_>>().join("\n\n");
    assert!(reply.blocks.iter().all(|b| { let t = b["text"]["text"].as_str().unwrap(); !t.trim().is_empty() && t.chars().count() <= SECTION_CHARS }));
    let words = |t: &str| t.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    assert_eq!(words(&text), words(&context), "every word, in order");

    // An approval Slack must not show the words of gets no thread reply.
    let secret = Ask { kind: AskKind::Approval, command: Some("make release".into()), context: Some(format!("{}\n\ntoken=abcdef1234567890", paragraph)), ..decision(&[]) };
    assert!(context_reply(&for_slack(&secret).0).is_none());
}

#[test]
fn sections_cut_long_lines_at_a_space_and_keep_paragraphs_together_while_they_fit() {
    assert_eq!(sections("one\n\n\n\ntwo", 20), vec!["one\n\ntwo"]);
    assert_eq!(sections("aaaa bbbb cccc", 10), vec!["aaaa bbbb", "cccc"]);
    assert_eq!(sections("see https://example.com/a/very/long/path ok", 20), vec!["see", "https://example.com/", "a/very/long/path ok"]);
    assert_eq!(sections("line one\nline two", 12), vec!["line one", "line two"]);
    assert_eq!(sections("ab\ncd", 5), vec!["ab\ncd"], "a line and its break fit exactly");
    assert!(sections("", 10).is_empty());
}

#[test]
fn a_long_command_is_in_the_thread_before_its_card_can_approve_it() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let command = (1..=121).map(|i| format!("echo step {} {}", i, "x".repeat(55))).collect::<Vec<_>>().join("\n");
    let ask = world.approval(&command);
    *slack.fail_on.borrow_mut() = Some("thread".into());
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages send exited with 1: Error: ratelimited".into()));
    engine.tick(&world.host, chrono::Utc::now());
    let ts = world.state().posts[0].ts.clone();
    let card = || slack.cards.borrow()[&ts].clone();
    assert!(actions(&card()).is_empty(), "no Approve while the command cannot be read");
    assert!(slack.text(&ts).contains("the first 5 of 121 lines"), "{}", slack.text(&ts));

    *slack.fail.borrow_mut() = None;
    engine.retry_at.clear();
    engine.tick(&world.host, chrono::Utc::now());
    let (under, whole) = slack.threads.borrow()[0].clone();
    assert_eq!((under, command_on(&whole)), (ts.clone(), command.clone()), "the thread has every line");
    assert_eq!(command_on(&card()).lines().count(), 6);
    assert_eq!(actions(&card()).len(), 2);
    assert!(slack.text(&ts).contains("<https://example.slack.com/whole|Read the whole command>"), "{}", slack.text(&ts));
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(slack.threads.borrow().len(), 1, "posted once");

    world.change(&ask.id, |a| a.close(AskStatus::Done, None, "user"));
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(command_on(&card()).lines().count(), 6, "the answered card stays short");
}

#[test]
fn a_long_command_slack_refuses_is_answered_in_the_window() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.approval(&["make"; 40].join("\n"));
    *slack.fail_on.borrow_mut() = Some("thread".into());
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages send exited with 1: Error: invalid_blocks".into()));
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    assert_eq!(post.whole, Some(Whole::Refused));
    assert!(actions(&slack.cards.borrow()[&post.ts]).is_empty());
    assert!(slack.text(&post.ts).contains("approve it in the twapp window (Slack did not confirm the whole command)"), "{}", slack.text(&post.ts));
    assert_eq!(slack.calls.borrow().iter().filter(|c| c.starts_with("thread")).count(), 1, "not tried again");
}

#[test]
fn a_long_command_whose_reply_did_not_confirm_is_sent_again_only_on_resume() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.approval(&["make"; 40].join("\n"));
    *slack.fail_on.borrow_mut() = Some("thread".into());
    *slack.fail.borrow_mut() = Some(CallError::Unsure("slck messages send exited cleanly but printed no ts".into()));
    engine.tick(&world.host, chrono::Utc::now());
    let ts = world.state().posts[0].ts.clone();
    *slack.fail.borrow_mut() = None;
    engine.tick(&world.host, chrono::Utc::now());
    let sends = || slack.calls.borrow().iter().filter(|c| c.starts_with("thread")).count();
    assert_eq!((sends(), world.state().posts[0].whole.clone()), (1, Some(Whole::Unsure)));
    assert!(world.state().routes["studio"].error.is_none(), "the route goes on");
    assert!(actions(&slack.cards.borrow()[&ts]).is_empty());
    assert!(slack.text(&ts).contains("may be in this thread"), "{}", slack.text(&ts));

    request_resume_at(&world.dir.join("state/state.json"), &["studio".into()]).unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(sends(), 2);
    assert_eq!(actions(&slack.cards.borrow()[&ts]).len(), 2);
}

#[test]
fn an_open_long_card_from_an_older_version_is_shortened() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let command = ["make"; 40].join("\n");
    world.approval(&command);
    engine.tick(&world.host, chrono::Utc::now());
    // As an older version left it: the whole command on the card, no reply.
    let path = world.dir.join("state/state.json");
    let mut state = world.state();
    let old = Card { text: "Approval".into(), blocks: command_blocks(&command) };
    state.posts[0].whole = None;
    state.posts[0].shown = old.digest();
    save_state(&path, &state).unwrap();
    let ts = state.posts[0].ts.clone();
    slack.cards.borrow_mut().insert(ts.clone(), old);
    slack.threads.borrow_mut().clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(command_on(&slack.cards.borrow()[&ts]).lines().count(), 6);
    assert_eq!(command_on(&slack.threads.borrow()[0].1), command);
}

#[test]
fn a_reply_denies_an_approval_and_never_gives_one() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.approval("make release");
    engine.tick(&world.host, chrono::Utc::now());
    let reply = |ts: &str, user: &str, text: &str| Reply { ts: ts.into(), user: user.into(), text: text.into() };
    *slack.replies.borrow_mut() = vec![reply("1790000100.000001", "U0OTHER001", "no"), reply("1790000200.000001", OWNER, "Approve!")];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open());
    assert!(slack.calls.borrow().iter().any(|c| c.contains("A reply cannot approve this.")));

    slack.replies.borrow_mut().push(reply("1790000300.000001", OWNER, "bump the minor &amp; retry"));
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    let denied = world.ask(&ask.id);
    assert_eq!((denied.status, denied.answer.as_deref(), denied.closed_by.as_deref()), (AskStatus::Dropped, Some("bump the minor & retry"), Some("slack")));
    let ts = world.state().posts[0].ts.clone();
    assert!(slack.text(&ts).contains("*Denied:* bump the minor &amp; retry\nDenied by <@U0OWNER001> in Slack"), "{}", slack.text(&ts));
}

#[test]
fn a_command_slack_must_not_show_is_only_announced() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.approval("deploy --password correcthorse");
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    let card = slack.cards.borrow()[&post.ts].clone();
    let all = serde_json::to_string(&card).unwrap();
    assert!(!all.contains("correcthorse") && !all.contains("Publishes") && actions(&card).is_empty(), "{}", all);
    *slack.clicks.borrow_mut() = Some(vec![world.press(&post, "1790000100.000001", OWNER, "twapp_approve", &approvals::key(&ask))]);
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open(), "nothing Slack did not show is approved there");

    world.change(&ask.id, |a| a.close(AskStatus::Done, None, "user"));
    engine.tick(&world.host, chrono::Utc::now());
    let all = serde_json::to_string(&slack.cards.borrow()[&post.ts]).unwrap();
    assert!(!all.contains("correcthorse") && all.contains("Approved"), "{}", all);
}

#[test]
fn a_request_nobody_waits_on_closes_and_a_late_click_approves_nothing() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.approval("make release");
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    *slack.clicks.borrow_mut() = Some(vec![world.press(&post, "1790000100.000001", OWNER, "twapp_approve", &approvals::key(&ask))]);
    world.change(&ask.id, |a| a.expires_at = Some(earlier().to_rfc3339()));
    engine.tick(&world.host, chrono::Utc::now());
    let ended = world.ask(&ask.id);
    assert_eq!((ended.status, ended.closed_by.as_deref()), (AskStatus::Dropped, Some("agent")));
    assert!(slack.text(&post.ts).contains("*Not approved:* Nobody answered before it expired"), "{}", slack.text(&post.ts));
}

#[test]
fn answers_given_while_a_session_works_reach_it_in_one_message() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    for title in ["Which font?", "Which colour?", "Which size?"] {
        world.add(AskKind::Decision, title, &["A", "B"]);
    }
    engine.tick(&world.host, chrono::Utc::now());
    let posts = world.state().posts;
    *slack.clicks.borrow_mut() = Some(posts.iter().map(|p| world.press(p, "1790000100.000001", OWNER, "twapp_pick_1", &option_key("A"))).collect());
    engine.tick(&world.host, chrono::Utc::now());
    let last = world.state().posts[2].ask.clone();
    world.change(&last, |a| a.delivered_at = Some(chrono::Utc::now().to_rfc3339()));
    world.host.waits.set(true);
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    let sent = world.host.sent.borrow().clone();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].1.starts_with("2 answers given in Slack while you worked"), "{}", sent[0].1);
    assert!(sent[0].1.contains("Which font?") && sent[0].1.contains("Which colour?") && !sent[0].1.contains("Which size?"));
    assert!(world.state().posts.iter().all(Post::finished));
}

// --- Clicks, taken apart from the passes ---------------------------------------

impl World {
    fn clicks<'a>(&self, engine: &Engine<&'a FakeSlack>, slack: &'a FakeSlack) -> clicks::Clicks<&'a FakeSlack> {
        clicks::Clicks::new(engine.routes[0].clone(), slack, engine.state_path.clone(), engine.shared.clone())
    }
}

#[test]
fn a_click_shows_on_its_card_before_the_next_pass_and_is_sent_on_once() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    let clicks = world.clicks(&engine, &slack);
    assert!(!clicks.take());
    *slack.clicks.borrow_mut() = Some(vec![
        world.press(&post, "1790000100.000001", "U0OTHER001", "twapp_pick_1", &option_key("Small")),
        world.press(&post, "1790000200.000001", OWNER, "twapp_pick_2", &option_key("Large")),
        world.press(&post, "1790000300.000001", OWNER, "twapp_pick_1", &option_key("Small")),
    ]);
    assert!(clicks.take());
    assert!(!clicks.take(), "once");
    assert_eq!((world.ask(&ask.id).answer.as_deref(), world.ask(&ask.id).closed_by.as_deref()), (Some("Large"), Some("slack")));
    assert!(!clicks.show_one());
    assert!(slack.text(&post.ts).contains("*Answer:* Large\nAnswered by <@U0OWNER001> in Slack"), "{}", slack.text(&post.ts));

    let calls = slack.calls.borrow().len();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.host.sent.borrow().is_empty(), "the session works");
    world.host.waits.set(true);
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.host.sent.borrow().len(), 1);
    assert_eq!(slack.calls.borrow()[calls..], [] as [String; 0], "the card is right already");
    assert!(world.state().posts[0].finished());
}

#[test]
fn approvals_show_first_and_a_card_the_engine_is_editing_waits() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let decision = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    let approval = world.approval("make release");
    engine.tick(&world.host, chrono::Utc::now());
    let posts = world.state().posts;
    assert_eq!(posts.iter().map(|p| p.ask.as_str()).collect::<Vec<_>>(), vec![approval.id.as_str(), decision.id.as_str()], "an approval request is posted first");
    let clicks = world.clicks(&engine, &slack);
    *slack.clicks.borrow_mut() = Some(vec![
        world.press(&posts[1], "1790000100.000001", OWNER, "twapp_pick_2", &option_key("Large")),
        world.press(&posts[0], "1790000200.000001", OWNER, "twapp_approve", &approvals::key(&approval)),
    ]);
    assert!(clicks.take());
    assert!(clicks.show_one());
    assert!(slack.text(&posts[0].ts).contains("*Approved.* It is running."));
    {
        let shared = engine.shared.clone();
        let _editing = shared.editing(&posts[1].ts);
        assert!(clicks.show_one(), "kept for after the engine's edit");
        assert!(!slack.text(&posts[1].ts).contains("*Answer:*"));
    }
    assert!(!clicks.show_one());
    assert!(slack.text(&posts[1].ts).contains("*Answer:* Large"));
}

#[test]
fn an_edit_that_hangs_stops_the_route_and_keeps_the_answer() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    let clicks = world.clicks(&engine, &slack);
    *slack.clicks.borrow_mut() = Some(vec![world.press(&post, "1790000100.000001", OWNER, "twapp_pick_2", &option_key("Large"))]);
    *slack.fail.borrow_mut() = Some(CallError::Hung("slck messages update did not answer within 30s".into()));
    assert!(clicks.take());
    clicks.show_one();
    let calls = slack.calls.borrow().len();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.state().routes["studio"].error.as_ref().unwrap().stopped);
    assert_eq!(slack.calls.borrow().len(), calls, "nothing raises a second keychain prompt");
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Large"));
    assert!(world.state().posts[0].deliver.is_some(), "the answer still goes to the session");
}

#[test]
fn a_pass_does_a_few_of_many_open_cards_and_comes_back_for_the_rest() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    for n in 0..12 {
        world.add(AskKind::Decision, &format!("Question {}?", n), &["Yes", "No"]);
    }
    let count = |what: &str| slack.calls.borrow().iter().filter(|c| c.starts_with(what)).count();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(count("post"), 5);
    assert!(engine.behind);
    world.approval("make release");
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.state().posts.iter().any(|p| p.kind == AskKind::Approval), "an approval request does not wait for them");
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(count("post"), 13);

    slack.calls.borrow_mut().clear();
    engine.polled.clear();
    for _ in 0..3 {
        engine.tick(&world.host, chrono::Utc::now());
    }
    let read: BTreeSet<String> = slack.calls.borrow().iter().filter(|c| c.starts_with("replies")).cloned().collect();
    assert_eq!((count("replies"), read.len()), (13, 13), "each thread once, over three passes");
    assert!(!engine.behind);
}

#[test]
fn a_listener_away_for_long_takes_the_buttons_off_and_the_cards_say_so_after() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    let start = chrono::Utc::now();
    engine.tick(&world.host, start);
    let ts = world.state().posts[0].ts.clone();
    let buttons = || actions(&slack.cards.borrow()[&ts]).len();

    *slack.clicks.borrow_mut() = None;
    engine.tick(&world.host, start + chrono::Duration::seconds(20));
    assert_eq!(buttons(), 2, "a moment without the listener edits nothing");
    engine.tick(&world.host, start + chrono::Duration::seconds(100));
    assert_eq!(buttons(), 0);
    *slack.clicks.borrow_mut() = Some(Vec::new());
    engine.tick(&world.host, start + chrono::Duration::seconds(120));
    assert_eq!(buttons(), 2);
    assert!(slack.text(&ts).contains("If you pressed one then, press it again."), "{}", slack.text(&ts));

    world.add(AskKind::Decision, "Which size?", &["Small", "Large"]);
    engine.tick(&world.host, start + chrono::Duration::seconds(140));
    let later = world.state().posts[1].ts.clone();
    assert!(!slack.text(&later).contains("press it again"), "posted after it");
}

// --- Replies after the answer --------------------------------------------------

fn said(ts: &str, user: &str, text: &str) -> Reply {
    Reply { ts: ts.into(), user: user.into(), text: text.into() }
}

fn link_of(ts: &str) -> String {
    format!("https://example.slack.com/p{}?thread_ts=1790000000.000001&cid=C0TEST0001", ts.replace('.', ""))
}

impl World {
    /// A pass with every thread that is still read due.
    fn read_all(&self, engine: &mut Engine<&FakeSlack>) {
        engine.polled.clear();
        engine.tick(&self.host, chrono::Utc::now());
    }
    /// A decision posted and answered "No" by a button, its answer sent.
    fn answered_by_button<'a>(&self, slack: &'a FakeSlack) -> (Engine<&'a FakeSlack>, Ask, Post) {
        *slack.clicks.borrow_mut() = Some(Vec::new());
        let mut engine = self.engine(slack);
        engine.tick(&self.host, earlier());
        let ask = self.add(AskKind::Decision, "Ship the build?", &["Yes", "No"]);
        engine.tick(&self.host, chrono::Utc::now());
        let post = self.state().posts[0].clone();
        *slack.clicks.borrow_mut() = Some(vec![self.press(&post, "1790000100.000001", OWNER, "twapp_pick_2", &option_key("No"))]);
        self.host.waits.set(true);
        engine.tick(&self.host, chrono::Utc::now());
        assert_eq!(self.host.sent.borrow().len(), 1, "the answer");
        self.host.sent.borrow_mut().clear();
        (engine, ask, post)
    }
    fn sent(&self) -> Vec<String> {
        self.host.sent.borrow().iter().map(|(_, text)| text.clone()).collect()
    }
}

/// What twapp said in threads.
fn told(slack: &FakeSlack) -> Vec<String> {
    slack.calls.borrow().iter().filter_map(|c| c.strip_prefix("reply C0TEST0001 1790000000.000001 ").map(str::to_string)).collect()
}

#[test]
fn a_reply_after_a_button_answer_reaches_the_session_as_a_note() {
    let world = World::new();
    let slack = FakeSlack::default();
    let (mut engine, ask, post) = world.answered_by_button(&slack);
    let before = world.ask(&ask.id);
    *slack.replies.borrow_mut() = vec![
        said(&post.ts, "U0BOT00001", "the question"),
        said("1790000110.000001", "U0OTHER001", "I would ship"),
        said("1790000120.000001", OWNER, "yes, once A &amp; B are in"),
    ];
    world.read_all(&mut engine);
    assert_eq!(
        world.sent(),
        vec![format!(
            "A later reply in Slack on the decision: Ship the build?\nRecorded answer: No\n\nReply: yes, once A & B are in\n(From slack:{} {})\n\nThis is a note from the user on that item, which stays as answered: nothing is reopened, changed or approved.",
            OWNER,
            link_of("1790000120.000001")
        )]
    );
    assert_eq!(told(&slack), vec!["Picked up this reply for clock work. The decision stays as answered."]);
    let after = world.ask(&ask.id);
    assert_eq!(after.later_replies, vec![LaterReply { ts: "1790000120.000001".into(), text: "yes, once A & B are in".into(), link: link_of("1790000120.000001"), user: None }]);
    assert_eq!(Ask { later_replies: Vec::new(), ..after }, before, "the item stays as answered");
    assert!(world.log().contains("ignored a reply from U0OTHER001 on decision"), "{}", world.log());

    // Nothing twice: not on later passes, nor in a new window.
    world.read_all(&mut engine);
    let mut restarted = world.engine(&slack);
    restarted.tick(&world.host, chrono::Utc::now());
    assert_eq!((world.sent().len(), told(&slack).len()), (1, 1));
    assert!(world.state().posts[0].late.is_empty());
}

#[test]
fn several_later_replies_go_in_order_and_one_without_text_is_named() {
    let world = World::new();
    let slack = FakeSlack::default();
    let (mut engine, _, _) = world.answered_by_button(&slack);
    *slack.replies.borrow_mut() = vec![said("1790000140.000001", OWNER, "third"), said("1790000120.000001", OWNER, "first"), said("1790000130.000001", OWNER, "")];
    world.host.waits.set(false);
    world.read_all(&mut engine);
    assert!(world.sent().is_empty(), "nothing is sent while the session works");
    // The window restarts before the session waits.
    let mut engine = world.engine(&slack);
    slack.replies.borrow_mut().push(said("1790000150.000001", OWNER, "fourth"));
    world.host.waits.set(true);
    world.read_all(&mut engine);
    let sent = world.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].starts_with("4 later replies in Slack, in order, on the decision: Ship the build?\nRecorded answer: No\n\nReply: first\n"), "{}", sent[0]);
    let at = |what: &str| sent[0].find(what).unwrap_or_else(|| panic!("no {:?} in {}", what, sent[0]));
    assert!(at("Reply: first") < at("Reply: (a reply without text") && at("Reply: (a reply without text") < at("Reply: third") && at("Reply: third") < at("Reply: fourth"));
    assert_eq!(
        told(&slack),
        vec![
            "Picked up these 3 replies for clock work. 1 without text: the session is told that, not what is in them. The decision stays as answered.",
            "Picked up this reply for clock work. The decision stays as answered."
        ]
    );
}

#[test]
fn replies_after_a_reply_or_a_window_answer_are_notes_and_the_answer_is_sent_once() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    *slack.replies.borrow_mut() = vec![said("1790000200.000001", OWNER, "2"), said("1790000300.000001", OWNER, "1")];
    world.read_all(&mut engine);
    world.read_all(&mut engine);
    world.host.waits.set(true);
    engine.tick(&world.host, chrono::Utc::now());
    let sent = world.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].starts_with("2 answers and notes given in Slack while you worked, oldest first.") && sent[0].find("My answer: Large") < sent[0].find("Reply: 1\n"), "{}", sent[0]);
    assert_eq!(sent[0].matches("p1790000200000001").count(), 1, "the reply that was the answer comes once: {}", sent[0]);
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Large"));

    // As if the window quit after recording the answer, before noting its
    // reply as seen.
    let path = world.dir.join("state/state.json");
    let mut state = world.state();
    state.posts[0].seen = Some("1790000100.000001".into());
    slack.replies.borrow_mut().truncate(1);
    save_state(&path, &state).unwrap();
    world.read_all(&mut engine);
    assert_eq!(world.sent().len(), 1, "the answer is not a later reply");

    let ask = world.add(AskKind::Decision, "Which colour?", &[]);
    slack.replies.borrow_mut().clear();
    engine.tick(&world.host, chrono::Utc::now());
    world.change(&ask.id, |a| a.close(AskStatus::Done, Some("Red"), "user"));
    engine.tick(&world.host, chrono::Utc::now());
    *slack.replies.borrow_mut() = vec![said("1790000400.000001", OWNER, "the dark one")];
    world.read_all(&mut engine);
    let sent = world.sent();
    assert!(sent[1..].iter().any(|m| m.contains("Which colour?\nRecorded answer: Red\n\nReply: the dark one\n")), "{:?}", sent);
}

#[test]
fn a_later_yes_approves_nothing() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.approval("make release");
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    *slack.clicks.borrow_mut() = Some(vec![world.press(&post, "1790000100.000001", OWNER, "twapp_deny", &approvals::key(&ask))]);
    engine.tick(&world.host, chrono::Utc::now());
    let denied = world.ask(&ask.id);
    assert_eq!(denied.status, AskStatus::Dropped);
    *slack.replies.borrow_mut() = vec![said("1790000200.000001", OWNER, "approve")];
    world.host.waits.set(true);
    world.read_all(&mut engine);
    assert_eq!(Ask { later_replies: Vec::new(), ..world.ask(&ask.id) }, denied);
    let sent = world.sent();
    assert!(sent[0].contains("on the approval request: Push the tag\nRecorded answer: Denied\n\nReply: approve\n"), "{}", sent[0]);
    assert!(sent[0].ends_with("It approves no command: to run one, ask again with `twapp approval run`."), "{}", sent[0]);
    assert_eq!(told(&slack), vec!["Picked up this reply for clock work. The approval request stays as answered."]);
}

#[test]
fn a_later_reply_for_a_session_that_ended_is_kept_and_the_thread_says_so() {
    let world = World::new();
    let slack = FakeSlack::default();
    let (mut engine, ask, _) = world.answered_by_button(&slack);
    *slack.replies.borrow_mut() = vec![said("1790000120.000001", OWNER, "not before Monday")];
    world.host.ended.set(true);
    world.read_all(&mut engine);
    world.read_all(&mut engine);
    assert!(world.sent().is_empty());
    assert_eq!(world.ask(&ask.id).later_replies[0].text, "not before Monday");
    assert_eq!(told(&slack), vec!["clock work is not running, so this reply is kept with the decision and sent once the session is opened again. The decision stays as answered."]);

    // Opened again, days later.
    world.host.ended.set(false);
    engine.tick(&world.host, chrono::Utc::now() + chrono::Duration::days(3));
    assert_eq!(world.sent().len(), 1);
    assert_eq!(told(&slack).len(), 1);

    // Picked up while it worked, and ended before its turn did.
    world.host.waits.set(false);
    slack.replies.borrow_mut().push(said("1790000130.000001", OWNER, "or Tuesday"));
    world.read_all(&mut engine);
    world.host.ended.set(true);
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    let said = told(&slack);
    assert_eq!(said.len(), 3, "{:?}", said);
    assert!(said[1].starts_with("Picked up") && said[2].starts_with("clock work is not running"), "{:?}", said);

    // Its directory deleted.
    std::fs::remove_dir_all(&world.session).unwrap();
    slack.replies.borrow_mut().push(super::Reply { ts: "1790000140.000001".into(), user: OWNER.into(), text: "hello?".into() });
    world.read_all(&mut engine);
    assert_eq!(told(&slack)[3], "clock work no longer exists, so this reply cannot reach it. The decision stays as answered.");
}

#[test]
fn twapps_own_replies_are_not_later_replies_even_posted_as_the_owner() {
    for user in ["U0BOT00001", OWNER] {
        let world = World::new();
        let slack = FakeSlack::default();
        let (mut engine, _, _) = world.answered_by_button(&slack);
        *slack.posts_as.borrow_mut() = Some(user);
        slack.replies.borrow_mut().push(said("1790000120.000001", OWNER, "why not"));
        for _ in 0..4 {
            world.read_all(&mut engine);
        }
        assert_eq!((world.sent().len(), told(&slack).len()), (1, 1), "as {}", user);
        world.host.ended.set(true);
        slack.replies.borrow_mut().extend([said("1790006000.000001", OWNER, "and another"), said("1790006000.000002", OWNER, "Recorded for clock work."), said("1790006000.000003", OWNER, NOT_APPROVED)]);
        for _ in 0..4 {
            world.read_all(&mut engine);
        }
        assert_eq!(told(&slack).len(), 2, "as {}: {:?}", user, told(&slack));
        assert_eq!(world.state().posts[0].late.len(), 1);
    }
}

#[test]
fn every_line_twapp_writes_about_later_replies_is_known_as_its_own() {
    let world = World::new();
    let slack = FakeSlack::default();
    let (_, _, post) = world.answered_by_button(&slack);
    let late = |text: &str| Late { reply: LaterReply { ts: "1.1".into(), text: text.into(), link: String::new(), user: None }, kept: false, told: false, told_kept: false, sent: false };
    let (words, file) = (late("words"), late(""));
    for replies in [vec![&words], vec![&file], vec![&words, &file]] {
        for kind in [AskKind::Decision, AskKind::Approval] {
            for (kept, there) in [(false, true), (true, true), (true, false)] {
                let line = late_told(&replies, "a & b", kind, kept, there);
                assert!(twapps_own(&post, &line), "{}", line);
            }
        }
    }
    for theirs in ["The decision stays as answered.", "Picked up the parcel", "Recorded for the archive.", "not before Monday"] {
        assert!(!twapps_own(&post, theirs), "{}", theirs);
    }
}

#[test]
fn a_failed_acknowledgement_is_made_again_and_the_reply_is_sent_once() {
    let world = World::new();
    let slack = FakeSlack::default();
    let (mut engine, _, _) = world.answered_by_button(&slack);
    *slack.replies.borrow_mut() = vec![said("1790000120.000001", OWNER, "why not")];
    *slack.fail_on.borrow_mut() = Some("reply".into());
    *slack.fail.borrow_mut() = Some(CallError::Failed("ratelimited".into()));
    world.read_all(&mut engine);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.sent().len(), 1, "the session does not wait for Slack");
    *slack.fail.borrow_mut() = None;
    engine.retry_at.clear();
    slack.calls.borrow_mut().clear();
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!((world.sent().len(), told(&slack).len()), (1, 1));
}

#[test]
fn a_reply_the_item_closed_before_is_left_as_a_later_reply() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    // Answered in the window between the pass reading the item and the
    // thread's reply being recorded.
    let mut state = world.state();
    let open = world.ask(&ask.id);
    world.change(&ask.id, |a| a.close(AskStatus::Done, Some("Small"), "user"));
    *slack.replies.borrow_mut() = vec![said("1790000200.000001", OWNER, "large, for the kiosk")];
    let to = state.posts[0].target();
    assert_eq!(engine.read_thread(&mut state, 0, Path::new(&world.session), &open, &to, chrono::Utc::now()), Ok(None));
    world.host.waits.set(true);
    world.read_all(&mut engine);
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Small"));
    assert!(world.sent()[0].contains("Recorded answer: Small\n\nReply: large, for the kiosk\n"), "{:?}", world.sent());
}

#[test]
fn answered_threads_are_read_slower_for_two_days_and_after_the_open_ones() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let closed: Vec<Ask> = (0..4).map(|n| world.add(AskKind::Decision, &format!("Answered {}?", n), &[])).collect();
    engine.tick(&world.host, chrono::Utc::now());
    for ask in &closed {
        world.change(&ask.id, |a| a.close(AskStatus::Done, Some("Yes"), "user"));
    }
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.state().posts.iter().all(Post::finished));
    let reads = || {
        let calls = slack.calls.borrow().iter().filter(|c| c.starts_with("replies")).count();
        slack.calls.borrow_mut().clear();
        calls
    };
    reads();
    world.read_all(&mut engine);
    assert_eq!((reads(), engine.behind), (4, false), "the pass's free room, and no pass sooner");
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(reads(), 0, "each once");

    let now = chrono::Utc::now();
    let post = world.state().posts[0].clone();
    let mut due = |ago: u64, at| {
        engine.polled.insert(post.key(), Instant::now().checked_sub(Duration::from_secs(ago)).unwrap());
        engine.is_due(&post, at)
    };
    assert!(!due(90, now) && due(121, now), "every two minutes for an hour");
    let later = now + chrono::Duration::hours(2);
    assert!(!due(500, later) && due(601, later), "then every ten");
    assert!(post.watched(now + chrono::Duration::hours(47)) && !post.watched(now + chrono::Duration::hours(49)));

    for n in 0..5 {
        world.add(AskKind::Decision, &format!("Open {}?", n), &[]);
    }
    engine.tick(&world.host, chrono::Utc::now());
    // Asked soon after the answered ones, they are in their thread.
    let open: Vec<String> = world.state().posts.iter().filter(|p| !p.closed).map(|p| p.root().to_string()).collect();
    slack.calls.borrow_mut().clear();
    world.read_all(&mut engine);
    let read: Vec<String> = slack.calls.borrow().iter().filter_map(|c| c.strip_prefix("replies C0TEST0001 ").map(str::to_string)).collect();
    assert!(read.len() == 5 && read.iter().all(|ts| open.contains(ts)), "open cards first, within the limit: {:?}", read);
}

#[test]
fn an_answered_card_deleted_in_slack_does_not_fail_its_route() {
    let world = World::new();
    let slack = FakeSlack::default();
    let (mut engine, _, _) = world.answered_by_button(&slack);
    *slack.fail_on.borrow_mut() = Some("replies".into());
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages thread exited with 1: Error: thread_not_found".into()));
    world.read_all(&mut engine);
    assert!(world.state().routes["studio"].error.is_none() && world.state().posts[0].gone);
    slack.calls.borrow_mut().clear();
    world.read_all(&mut engine);
    assert!(slack.calls.borrow().is_empty(), "not read again");
}

/// A route that posts only while the user is away, and what its session shows.
fn away_route() -> SlackRoute {
    SlackRoute { when: SlackWhen::Away, ..route("studio", "C0TEST0001", OWNER) }
}

fn at_the_mac(idle: u64) -> Signals {
    Signals { idle: Some(Duration::from_secs(idle)), ..Default::default() }
}

fn posts(slack: &FakeSlack) -> usize {
    slack.calls.borrow().iter().filter(|c| c.starts_with("post")).count()
}

#[test]
fn an_ask_raised_at_the_mac_goes_to_slack_only_once_the_user_leaves() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = Engine::new(vec![away_route()], &slack, world.dir.join("state/state.json"));
    let start = chrono::Utc::now();
    engine.tick(&world.host, earlier());
    let shown = || world.host.shown.borrow()[&world.session].clone();

    *world.host.signals.borrow_mut() = at_the_mac(3);
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, start);
    assert_eq!(posts(&slack), 0);
    assert_eq!((shown().held, shown().posted.len()), (vec![ask.id.clone()], 0), "the window says it was asked only there");

    // The keyboard rests, but not for long enough.
    *world.host.signals.borrow_mut() = at_the_mac(290);
    engine.tick(&world.host, start + chrono::Duration::seconds(290));
    assert_eq!(posts(&slack), 0);

    *world.host.signals.borrow_mut() = at_the_mac(301);
    engine.tick(&world.host, start + chrono::Duration::seconds(301));
    assert_eq!(posts(&slack), 1);
    assert_eq!((shown().held.len(), shown().posted.contains_key(&ask.id)), (0, true));

    // Back at the Mac: the window shows it as it did, and an answer given
    // there closes its card.
    *world.host.signals.borrow_mut() = at_the_mac(1);
    let second = world.add(AskKind::Decision, "Which color?", &[]);
    engine.tick(&world.host, start + chrono::Duration::seconds(400));
    assert_eq!(posts(&slack), 1, "a new ask stays in the window again");
    assert_eq!((shown().held, shown().posted.contains_key(&ask.id)), (vec![second.id], true));
    asks::update(Path::new(&world.session), &ask.id, |a| {
        a.close(AskStatus::Done, Some("Large"), "user");
        Ok(())
    })
    .unwrap();
    engine.tick(&world.host, start + chrono::Duration::seconds(420));
    let state = world.state();
    assert!(state.posts[0].closed);
    assert!(slack.text(&state.posts[0].ts).contains(":white_check_mark: *2.* Large"));
    assert!(shown().posted.is_empty());
    let log = world.log();
    assert_eq!(log.matches("so asks stay in the window").count(), 2, "{}", log);
    assert!(log.contains("you are away (the keyboard and mouse are idle)"), "{}", log);
}

#[test]
fn an_ask_answered_at_the_mac_never_reaches_slack() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = Engine::new(vec![away_route()], &slack, world.dir.join("state/state.json"));
    *world.host.signals.borrow_mut() = at_the_mac(3);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    asks::update(Path::new(&world.session), &ask.id, |a| {
        a.close(AskStatus::Done, Some("Small"), "user");
        Ok(())
    })
    .unwrap();
    *world.host.signals.borrow_mut() = Signals { locked: true, ..at_the_mac(3) };
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(posts(&slack), 0);
}

#[test]
fn away_by_any_sign_or_none_at_all_posts_at_once() {
    let now = chrono::Utc::now();
    for signals in [
        Signals { locked: true, ..at_the_mac(1) },
        Signals { display_asleep: true, ..at_the_mac(1) },
        Signals { remote_prompt: Some(now - chrono::Duration::seconds(10)), ..at_the_mac(40) },
        Signals::default(),
    ] {
        let world = World::new();
        let slack = FakeSlack::default();
        let mut engine = Engine::new(vec![away_route()], &slack, world.dir.join("state/state.json"));
        engine.tick(&world.host, earlier());
        world.add(AskKind::Decision, "Which font?", &[]);
        *world.host.signals.borrow_mut() = signals.clone();
        engine.tick(&world.host, now);
        assert_eq!(posts(&slack), 1, "{:?}", signals);
    }
}

#[test]
fn a_route_that_always_posts_does_not_ask_where_the_user_is() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    *world.host.signals.borrow_mut() = at_the_mac(1);
    engine.tick(&world.host, earlier());
    world.add(AskKind::Decision, "Which font?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(posts(&slack), 1);
    assert!(!world.log().contains("at the Mac"));
}

#[test]
fn an_ask_held_for_over_a_week_is_still_posted_when_the_user_leaves() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = Engine::new(vec![away_route()], &slack, world.dir.join("state/state.json"));
    *world.host.signals.borrow_mut() = at_the_mac(3);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &[]);
    let later = chrono::Utc::now() + chrono::Duration::days(8);
    engine.tick(&world.host, later);
    assert_eq!(posts(&slack), 0);
    *world.host.signals.borrow_mut() = Signals { locked: true, ..at_the_mac(3) };
    engine.tick(&world.host, later);
    assert_eq!(world.state().posts.iter().map(|p| p.ask.clone()).collect::<Vec<_>>(), vec![ask.id]);
}

// --- Decisions asked of a teammate ---------------------------------------------

const DANA: &str = "U0DANA0001";

impl World {
    /// A decision asked of Dana, as `twapp decision add --ask Dana` records it.
    fn add_asked(&self, title: &str, options: &[&str]) -> Ask {
        let fields = asks::Fields {
            options: options.iter().map(|o| o.to_string()).collect(),
            asked: vec![asks::Asked { id: DANA.into(), name: "Dana".into() }],
            ..Default::default()
        };
        asks::add(Path::new(&self.session), AskKind::Decision, title, fields).unwrap().0
    }
}

#[test]
fn an_asked_decision_posts_at_once_and_mentions_the_people_asked() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = Engine::new(vec![away_route()], &slack, world.dir.join("state/state.json"));
    engine.tick(&world.host, earlier());
    *world.host.signals.borrow_mut() = at_the_mac(3);
    let mine = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    let asked = world.add_asked("Keep your hand edit?", &["Keep", "Revert"]);
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(posts(&slack), 1, "the user's own decision waits for them to leave; the teammate's does not");
    assert_eq!(world.host.shown.borrow()[&world.session].held, vec![mine.id]);
    let post = world.state().posts[0].clone();
    assert_eq!((post.ask.as_str(), post.asked.clone()), (asked.id.as_str(), vec![DANA.to_string()]));
    let card = slack.cards.borrow()[&post.ts].clone();
    let text = shown(&card);
    assert!(text.ends_with(&format!("<@{}> you are asked this. Reply in this thread to answer, with a number to pick that option; your reply answers it, for this question only.", DANA)), "{}", text);
    assert!(!text.contains(OWNER) && !card.text.contains(OWNER), "the owner is not mentioned: {}", card.text);
    assert!(card.text.contains(&format!("<@{}>", DANA)));

    // With buttons, the click is theirs too.
    let mut ask = world.ask(&asked.id);
    ask.asked = vec![asks::Asked { id: DANA.into(), name: "Dana".into() }, asks::Asked { id: "U0SAM00001".into(), name: "Sam".into() }];
    let text = shown(&open_card(&ask, from("s"), OWNER, true, None));
    assert!(text.ends_with("<@U0DANA0001> <@U0SAM00001> you are asked this. Pick an option, or reply in this thread (a number picks that option); your click or reply answers it, for this question only."), "{}", text);
}

#[test]
fn an_asked_persons_reply_answers_and_reaches_the_session_as_theirs() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add_asked("Keep your hand edit?", &["Keep", "Revert"]);
    engine.tick(&world.host, chrono::Utc::now());
    let ts = world.state().posts[0].ts.clone();
    *slack.replies.borrow_mut() = vec![said("1790000100.000001", "U0OTHER001", "1"), said("1790000200.000001", DANA, "2")];
    world.host.waits.set(true);
    world.read_all(&mut engine);
    engine.tick(&world.host, chrono::Utc::now());

    let answered = world.ask(&ask.id);
    assert_eq!(answered.answer.as_deref(), Some("Revert"), "the person asked answers; anyone else is passed over");
    let link = "https://example.slack.com/p1790000200000001?thread_ts=1790000000.000001&cid=C0TEST0001";
    assert_eq!(answered.source, Some(format!("slack:{} {}", DANA, link)));
    assert!(slack.text(&ts).contains(&format!("Answered by <@{}> in Slack", DANA)), "{}", slack.text(&ts));
    assert_eq!(
        world.sent(),
        vec![format!(
            "Decision on: Keep your hand edit?\nDana's answer (Slack user {}), whom you asked: Revert\n\nThis answers only this question, from Dana. It is not the user's answer, and not their go-ahead for anything else. (From slack:{} {}; recorded with `twapp decision`.)",
            DANA, DANA, link
        )]
    );
    assert!(world.log().contains("ignored a reply from U0OTHER001 on decision"), "{}", world.log());
}

#[test]
fn an_asked_persons_click_answers_and_the_owner_can_still_answer() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let first = world.add_asked("Keep your hand edit?", &["Keep", "Revert"]);
    let second = world.add_asked("Ship with your flag on?", &["Yes", "No"]);
    engine.tick(&world.host, chrono::Utc::now());
    let posts = world.state().posts;
    *slack.clicks.borrow_mut() = Some(vec![
        world.press(&posts[0], "1790000100.000001", "U0OTHER001", "twapp_pick_1", &option_key("Keep")),
        world.press(&posts[0], "1790000200.000001", DANA, "twapp_pick_2", &option_key("Revert")),
        world.press(&posts[1], "1790000300.000001", OWNER, "twapp_pick_1", &option_key("Yes")),
    ]);
    engine.tick(&world.host, chrono::Utc::now());
    let (first, second) = (world.ask(&first.id), world.ask(&second.id));
    assert_eq!((first.answer.as_deref(), second.answer.as_deref()), (Some("Revert"), Some("Yes")));
    assert!(first.source.as_deref().unwrap().starts_with(&format!("slack:{} ", DANA)));
    assert!(second.source.as_deref().unwrap().starts_with(&format!("slack:{} ", OWNER)));
    assert!(first.message().contains("Dana's answer"));
    assert!(second.message().contains("\nMy answer: Yes\n"), "the owner's answer is the user's own: {}", second.message());
    assert!(world.log().contains("ignored a click on twapp_pick_1 by U0OTHER001"), "{}", world.log());
}

#[test]
fn a_later_reply_from_the_person_asked_reaches_the_session_as_their_note() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add_asked("Keep your hand edit?", &["Keep", "Revert"]);
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    *slack.clicks.borrow_mut() = Some(vec![world.press(&post, "1790000100.000001", DANA, "twapp_pick_1", &option_key("Keep"))]);
    world.host.waits.set(true);
    engine.tick(&world.host, chrono::Utc::now());
    world.host.sent.borrow_mut().clear();

    *slack.replies.borrow_mut() = vec![said("1790000110.000001", "U0OTHER001", "revert it"), said("1790000120.000001", DANA, "keep it until Friday")];
    world.read_all(&mut engine);
    assert_eq!(
        world.sent(),
        vec![format!(
            "A later reply in Slack on the decision: Keep your hand edit?\nRecorded answer: Keep\n\nReply from Dana (Slack user {}), whom you asked: keep it until Friday\n(From slack:{} {})\n\nThis is a note on that item, which stays as answered: nothing is reopened, changed or approved. A reply from someone you asked is theirs, not the user's, and covers only this question.",
            DANA,
            DANA,
            link_of("1790000120.000001")
        )]
    );
    let kept = world.ask(&ask.id).later_replies;
    assert_eq!((kept.len(), kept[0].user.as_deref()), (1, Some(DANA)));
    assert!(world.log().contains("ignored a reply from U0OTHER001 on decision"), "{}", world.log());
}

#[test]
fn a_person_the_route_does_not_list_is_neither_mentioned_nor_heard() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    // The asks file is the session's to write: it names Sam, whom the route
    // does not list, beside Dana.
    let fields = asks::Fields {
        options: vec!["Keep".into(), "Revert".into()],
        asked: vec![asks::Asked { id: "U0SAM00001".into(), name: "Sam".into() }, asks::Asked { id: DANA.into(), name: "Dana".into() }],
        ..Default::default()
    };
    let ask = asks::add(Path::new(&world.session), AskKind::Decision, "Keep your hand edit?", fields).unwrap().0;
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    assert_eq!(post.asked, vec![DANA.to_string()]);
    let text = slack.text(&post.ts);
    assert!(text.contains(&format!("<@{}> you are asked this.", DANA)) && !text.contains("U0SAM00001"), "{}", text);
    assert!(world.log().contains("names U0SAM00001, not among route studio's people; not asked"), "{}", world.log());

    *slack.clicks.borrow_mut() = Some(vec![world.press(&post, "1790000100.000001", "U0SAM00001", "twapp_pick_1", &option_key("Keep"))]);
    *slack.replies.borrow_mut() = vec![said("1790000110.000001", "U0SAM00001", "1")];
    world.read_all(&mut engine);
    assert!(world.ask(&ask.id).is_open(), "neither Sam's click nor reply answers it");

    // Dana leaves the route's people: from then on hers does not count either.
    let mut engine = Engine::new(vec![SlackRoute { people: vec![], ..route("studio", "C0TEST0001", OWNER) }], &slack, world.dir.join("state/state.json"));
    *slack.replies.borrow_mut() = vec![said("1790000120.000001", DANA, "2")];
    world.read_all(&mut engine);
    assert!(world.ask(&ask.id).is_open());
    assert!(world.state().posts[0].asked.is_empty());
}

#[test]
fn a_teammate_named_on_an_approval_by_hand_cannot_approve_it() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    // `--ask` refuses approvals, but the asks file is the session's to write.
    let ask = world.approval("git push origin v1.2.0");
    world.change(&ask.id, |a| a.asked = vec![asks::Asked { id: DANA.into(), name: "Dana".into() }]);
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    assert!(post.asked.is_empty(), "only a decision asks anyone");
    assert!(!slack.text(&post.ts).contains(DANA), "{}", slack.text(&post.ts));

    *slack.clicks.borrow_mut() = Some(vec![world.press(&post, "1790000100.000001", DANA, "twapp_approve", &approvals::key(&ask))]);
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open(), "only the owner approves a command");
}

#[test]
fn stages_that_do_not_fit_count_the_finished_ones_and_then_the_rest() {
    let stage = |state: &str, i: usize| asks::Stage { state: state.into(), text: format!("step {} {}", i, "x".repeat(100)), url: None };
    let mut many: Vec<asks::Stage> = (0..40).map(|i| stage("done", i)).collect();
    many.push(stage("working", 40));
    let shown = stages(&many).unwrap();
    assert!(shown.starts_with(":white_check_mark: 40 done\n:large_blue_circle: step 40"), "{}", shown);
    let crowded: Vec<asks::Stage> = (0..60).map(|i| stage("working", i)).collect();
    let shown = stages(&crowded).unwrap();
    assert!(shown.chars().count() <= SECTION_CHARS && shown.ends_with(" more"), "{}", shown);
}

#[test]
fn an_approval_asked_soon_after_one_was_answered_goes_in_its_thread_and_takes_the_replies_after_it() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = Engine::new(vec![SlackRoute { follow_ups: crate::cli::config::SlackFollowUps::Approvals, ..route("studio", "C0TEST0001", OWNER) }], &slack, world.dir.join("state/state.json"));
    engine.tick(&world.host, earlier());
    let first = world.approval("git push origin v1.2.0");
    engine.tick(&world.host, chrono::Utc::now());
    let parent = world.state().posts[0].ts.clone();
    *slack.replies.borrow_mut() = vec![said("1790000200.000001", OWNER, "tell me more about the change?")];
    world.read_all(&mut engine);
    world.read_all(&mut engine);
    assert!(!world.ask(&first.id).is_open());
    assert!(world.state().posts[0].closed);

    // Asked again: in the first card's thread, not the channel.
    let again = world.approval("git push origin v1.2.0 --follow-tags");
    engine.tick(&world.host, chrono::Utc::now());
    let threaded = world.state().posts.iter().find(|p| p.ask == again.id).cloned().unwrap();
    assert_eq!(threaded.thread.as_deref(), Some(parent.as_str()));
    assert!(slack.threads.borrow().iter().any(|(under, card)| *under == parent && card.text.contains("Push the tag")));

    // A reply after it answers it, and is no later note on the first.
    slack.replies.borrow_mut().push(said("1790000300.000001", OWNER, "not yet"));
    world.read_all(&mut engine);
    world.read_all(&mut engine);
    assert_eq!(world.ask(&again.id).answer.as_deref(), Some("not yet"));
    assert!(world.ask(&first.id).later_replies.is_empty(), "{:?}", world.ask(&first.id).later_replies);

    // Long after the last answer, or before it, a new request goes to the channel.
    let state = world.state();
    let closed = chrono::DateTime::parse_from_rfc3339(state.posts[0].closed_at.as_deref().unwrap()).unwrap();
    let at = |minutes: i64| (closed + chrono::Duration::minutes(minutes)).to_rfc3339();
    let session = state.posts[0].session.clone();
    let route = engine.routes.iter().find(|r| r.name == state.posts[0].route).unwrap().clone();
    let moved = SlackRoute { channel: "C0OTHER001".into(), ..route.clone() };
    let approval = AskKind::Approval;
    assert_eq!(follows(&state, &session, &moved, approval, &at(30)), None, "a route moved to another channel");
    assert_eq!(follows(&state, &session, &route, approval, &at(30)).as_deref(), Some(parent.as_str()));
    assert_eq!(follows(&state, &session, &route, AskKind::Decision, &at(30)), None, "a decision is a card of its own");
    assert_eq!(follows(&state, &session, &route, approval, &at(FOLLOW_UP_MINUTES + 120)), None);
    assert_eq!(follows(&state, &session, &route, approval, &at(-30)), None);
    assert_eq!(follows(&state, "/elsewhere", &route, approval, &at(30)), None, "another session's request");
    let separate = SlackRoute { follow_ups: crate::cli::config::SlackFollowUps::Separate, ..route.clone() };
    assert_eq!(follows(&state, &session, &separate, approval, &at(30)), None, "separate posts, the default");
    let all = SlackRoute { follow_ups: crate::cli::config::SlackFollowUps::All, ..route.clone() };
    assert_eq!(follows(&state, &session, &all, AskKind::Decision, &at(30)).as_deref(), Some(parent.as_str()), "with all, a decision follows too");

    // An approved card whose command still runs (open to show its result)
    // waits for no answer: a request soon after its answer follows it.
    let mut running = state.clone();
    running.posts[0].closed = false;
    running.posts[0].closed_at = None;
    running.posts[0].answered_at = Some(at(0));
    assert_eq!(follows(&running, &session, &route, approval, &at(1)).as_deref(), Some(parent.as_str()), "the earlier command still runs");
    running.posts[0].answered_at = None;
    assert_eq!(follows(&running, &session, &route, approval, &at(1)), None, "the earlier card still waits for its answer");

    // While a card in the thread waits for an answer, a new request goes to the channel.
    let waiting = world.approval("git push origin v1.2.1");
    engine.tick(&world.host, chrono::Utc::now());
    let third = world.approval("git push origin v1.2.2");
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    let of = |id: &str| state.posts.iter().find(|p| p.ask == id).cloned().unwrap();
    assert_eq!(of(&waiting.id).thread.as_deref(), Some(parent.as_str()));
    assert_eq!(of(&third.id).thread, None, "{:?}", of(&third.id));
}

#[test]
fn an_approval_asked_while_the_approved_one_still_runs_goes_in_its_thread() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = Engine::new(vec![SlackRoute { follow_ups: crate::cli::config::SlackFollowUps::Approvals, ..route("studio", "C0TEST0001", OWNER) }], &slack, world.dir.join("state/state.json"));
    engine.tick(&world.host, earlier());
    let first = world.approval("mdep release api --version 1.2.0 -e uat --execute");
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts[0].clone();
    slack.clicks.borrow_mut().as_mut().unwrap().push(world.press(&post, "1790000400.000001", OWNER, "twapp_approve", &approvals::key(&first)));
    world.host.waits.set(true);
    engine.tick(&world.host, chrono::Utc::now());
    let running = world.state().posts[0].clone();
    assert!(world.ask(&first.id).running());
    assert!(!running.closed, "open to show the command's result");
    assert!(running.answered_at.is_some(), "but answered");

    let next = world.approval("mdep release api --version 1.2.0 -e prd --execute");
    engine.tick(&world.host, chrono::Utc::now());
    let threaded = world.state().posts.into_iter().find(|p| p.ask == next.id).unwrap();
    assert_eq!(threaded.thread.as_deref(), Some(post.ts.as_str()), "in the running card's thread");
}

#[test]
fn a_decision_asked_soon_after_one_was_answered_is_a_card_of_its_own() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let first = world.add(AskKind::Decision, "Is the half-grown look right?", &["Yes", "Adjust (say what)"]);
    engine.tick(&world.host, chrono::Utc::now());
    *slack.replies.borrow_mut() = vec![said("1790000200.000001", OWNER, "1")];
    world.read_all(&mut engine);
    world.read_all(&mut engine);
    assert!(!world.ask(&first.id).is_open());

    let next = world.add(AskKind::Decision, "Which body shape?", &["Rounder", "Leaner"]);
    engine.tick(&world.host, chrono::Utc::now());
    let posted = world.state().posts.into_iter().find(|p| p.ask == next.id).unwrap();
    assert_eq!(posted.thread, None, "posted in the channel");
    assert!(slack.threads.borrow().iter().all(|(_, card)| !card.text.contains("Which body shape?")));
}

#[test]
fn a_follow_up_whose_card_was_deleted_goes_to_the_channel() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = Engine::new(vec![SlackRoute { follow_ups: crate::cli::config::SlackFollowUps::Approvals, ..route("studio", "C0TEST0001", OWNER) }], &slack, world.dir.join("state/state.json"));
    engine.tick(&world.host, earlier());
    let first = world.approval("git push origin v1.2.0");
    engine.tick(&world.host, chrono::Utc::now());
    *slack.replies.borrow_mut() = vec![said("1790000200.000001", OWNER, "not yet")];
    world.read_all(&mut engine);
    world.read_all(&mut engine);
    assert!(!world.ask(&first.id).is_open());

    *slack.fail_on.borrow_mut() = Some("thread ".into());
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages send exited with 1: Error: thread_not_found".into()));
    let again = world.approval("git push origin v1.2.0 --follow-tags");
    engine.tick(&world.host, chrono::Utc::now());
    let state = world.state();
    let posted = state.posts.iter().find(|p| p.ask == again.id).expect("posted");
    assert_eq!(posted.thread, None);
    assert!(state.posts.iter().find(|p| p.ask == first.id).unwrap().gone);
    assert!(state.routes.values().all(|r| r.error.is_none()), "the route carries on");
}

fn reminding_route() -> SlackRoute {
    SlackRoute { remind: Some(crate::cli::config::SlackRemind::default()), ..route("studio", "C0TEST0001", OWNER) }
}

fn noon(_: chrono::DateTime<chrono::Utc>) -> chrono::NaiveTime {
    chrono::NaiveTime::from_hms_opt(12, 0, 0).unwrap()
}

fn night(_: chrono::DateTime<chrono::Utc>) -> chrono::NaiveTime {
    chrono::NaiveTime::from_hms_opt(23, 30, 0).unwrap()
}

/// The reminders posted in threads so far.
fn reminders(slack: &FakeSlack) -> Vec<String> {
    slack.calls.borrow().iter().filter(|c| c.starts_with("reply ") && c.contains("Still waiting on")).cloned().collect()
}

#[test]
fn an_open_decision_is_reminded_of_after_three_hours_then_daily_three_times_never_at_night() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = Engine::new(vec![reminding_route()], &slack, world.dir.join("state/state.json"));
    engine.local_time = noon;
    engine.tick(&world.host, earlier());
    let start = chrono::Utc::now();
    let ask = world.add(AskKind::Decision, "Which <font>?", &["Small", "Large"]);
    engine.tick(&world.host, start);
    let ts = world.state().posts[0].ts.clone();
    let hours = |h: i64, m: i64| start + chrono::Duration::hours(h) + chrono::Duration::minutes(m);

    engine.tick(&world.host, hours(2, 59));
    assert!(reminders(&slack).is_empty(), "not before three hours");
    engine.tick(&world.host, hours(3, 0));
    assert_eq!(reminders(&slack), vec![format!("reply C0TEST0001 {} <@{}> Still waiting on this one: Which &lt;font&gt;?", ts, OWNER)]);
    engine.tick(&world.host, hours(3, 1));
    engine.tick(&world.host, hours(26, 59));
    assert_eq!(reminders(&slack).len(), 1, "at most once a day");

    engine.local_time = night;
    engine.tick(&world.host, hours(27, 0));
    assert_eq!(reminders(&slack).len(), 1, "none in the quiet hours");
    engine.local_time = noon;
    engine.tick(&world.host, hours(32, 0));
    assert_eq!(reminders(&slack).len(), 2, "the one held for the night goes in the morning");
    engine.tick(&world.host, hours(56, 0));
    engine.tick(&world.host, hours(90, 0));
    assert_eq!(reminders(&slack).len(), 3);
    assert_eq!(world.state().posts[0].reminders, 3);
    assert!(world.log().contains(&format!("reminded the owner of decision {} from {} in its thread (reminder 3 of 3)", ask.id, world.session)), "{}", world.log());
    assert!(!slack.calls.borrow().iter().any(|c| c.starts_with("reply") && c.contains("Recorded")), "a reminder is not taken for an answer");
}

#[test]
fn a_reminder_stops_once_the_item_is_answered_and_waits_while_the_user_is_at_the_mac() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = Engine::new(vec![SlackRoute { when: SlackWhen::Away, ..reminding_route() }], &slack, world.dir.join("state/state.json"));
    engine.local_time = noon;
    engine.tick(&world.host, earlier());
    let start = chrono::Utc::now();
    let ask = world.add(AskKind::Decision, "Which font?", &[]);
    let other = world.add(AskKind::Decision, "Which colour?", &[]);
    engine.tick(&world.host, start);
    assert_eq!(world.state().posts.len(), 2);

    *world.host.signals.borrow_mut() = at_the_mac(3);
    engine.tick(&world.host, start + chrono::Duration::hours(4));
    assert!(reminders(&slack).is_empty(), "the window shows it while the user is there");

    asks::update(Path::new(&world.session), &ask.id, |a| {
        a.close(AskStatus::Done, Some("Small"), "user");
        Ok(())
    })
    .unwrap();
    *world.host.signals.borrow_mut() = Signals::default();
    engine.tick(&world.host, start + chrono::Duration::hours(5));
    let sent = reminders(&slack);
    assert_eq!(sent.len(), 1, "{:?}", sent);
    assert!(sent[0].ends_with("Which colour?"), "only the open one: {:?}", sent);
    assert_eq!(world.state().posts.iter().map(|p| (p.ask.clone(), p.reminders)).collect::<Vec<_>>(), vec![(ask.id.clone(), 0), (other.id.clone(), 1)]);
}

#[test]
fn a_bump_reminds_at_once_mentions_whom_it_asks_and_counts_toward_no_limit() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = Engine::new(vec![SlackRoute { remind: None, ..route("studio", "C0TEST0001", OWNER) }], &slack, world.dir.join("state/state.json"));
    engine.local_time = night;
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &[]);
    let state_path = world.dir.join("state/state.json");
    assert!(request_bump_at(&state_path, &world.session, &ask.id).unwrap_err().contains("is not in Slack"));
    asks::update(Path::new(&world.session), &ask.id, |a| {
        a.asked = vec![asks::Asked { id: "U0DANA0001".into(), name: "Dana".into() }];
        Ok(())
    })
    .unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    let ts = world.state().posts[0].ts.clone();

    assert_eq!(request_bump_at(&state_path, &world.session, &ask.id).unwrap(), Some(format!("https://example.slack.com/p{}", ts.replace('.', ""))));
    request_bump_at(&state_path, &world.session, &ask.id).unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(reminders(&slack), vec![format!("reply C0TEST0001 {} <@{}> <@U0DANA0001> Still waiting on this one: Which font?", ts, OWNER)], "once, at night too, with the route's reminders off");
    let post = &world.state().posts[0];
    assert_eq!((post.reminders, post.reminded_at.is_some()), (0, true));

    asks::update(Path::new(&world.session), &ask.id, |a| {
        a.close(AskStatus::Done, Some("Small"), "user");
        Ok(())
    })
    .unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(request_bump_at(&state_path, &world.session, &ask.id).unwrap_err().contains("closed"));
}

#[test]
fn twapps_reminders_are_its_own_and_not_answers() {
    let mut post = Post { from: Some(PostedFrom { session: "clock work".into(), effort: None }), ..world_post() };
    post.reminded = vec!["<@U0OWNER001> Still waiting on this one: Which &lt;font&gt;?".into()];
    assert!(twapps_own(&post, "<@U0OWNER001> Still waiting on this one: Which &lt;font&gt;?"));
    assert!(twapps_own(&post, " <@U0OWNER001> Still waiting on this one: Which <font>? "), "as Slack may give it back");
    for theirs in ["<@U0OWNER001> Still waiting on this one: Which colour?", "Still waiting on this one: Which <font>?", "<@U0OWNER001> 2", "Large"] {
        assert!(!twapps_own(&post, theirs), "only what twapp posted: {}", theirs);
    }
}

#[test]
fn a_reminder_that_failed_is_sent_again_and_one_that_may_have_gone_is_not() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = Engine::new(vec![reminding_route()], &slack, world.dir.join("state/state.json"));
    engine.local_time = noon;
    engine.tick(&world.host, earlier());
    let start = chrono::Utc::now();
    world.add(AskKind::Decision, "Which font?", &[]);
    engine.tick(&world.host, start);
    let at = |h: i64| start + chrono::Duration::hours(h);

    *slack.fail_on.borrow_mut() = Some("reply".into());
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages send exited with 1: ratelimited".into()));
    engine.tick(&world.host, at(4));
    assert_eq!(reminders(&slack).len(), 1, "tried");
    let post = world.state().posts[0].clone();
    assert_eq!((post.reminders, post.reminded_at.clone(), post.reminded.len()), (0, None, 0), "put back");

    *slack.fail.borrow_mut() = None;
    engine.retry_at.clear();
    engine.tick(&world.host, at(5));
    assert_eq!(reminders(&slack).len(), 2, "sent once the route's calls go again");
    assert_eq!(world.state().posts[0].reminders, 1);

    *slack.fail.borrow_mut() = Some(CallError::Unsure("slck messages send printed no ts".into()));
    engine.tick(&world.host, at(30));
    assert_eq!(world.state().posts[0].reminders, 2, "kept: it may be in the thread");
    assert!(world.log().contains("may be in its thread (reminder 2 of 3)"), "{}", world.log());
    *slack.fail.borrow_mut() = None;
    engine.retry_at.clear();
    engine.tick(&world.host, at(31));
    assert_eq!(reminders(&slack).len(), 3, "not sent again");
}

#[test]
fn a_bump_request_stays_until_its_reminder_is_posted() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = Engine::new(vec![route("studio", "C0TEST0001", OWNER)], &slack, world.dir.join("state/state.json"));
    engine.local_time = noon;
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &[]);
    engine.tick(&world.host, chrono::Utc::now());
    let state_path = world.dir.join("state/state.json");
    let requests = || std::fs::read_dir(world.dir.join("state/bump")).map(|d| d.count()).unwrap_or(0);
    request_bump_at(&state_path, &world.session, &ask.id).unwrap();
    request_bump_at(&state_path, &world.session, &ask.id).unwrap();
    assert_eq!(requests(), 2, "one file each, so none overwrites another");

    *slack.fail_on.borrow_mut() = Some("reply".into());
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages send exited with 1: ratelimited".into()));
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(requests(), 2, "kept after a failure");
    // A window started again finds them.
    let mut engine = Engine::new(vec![route("studio", "C0TEST0001", OWNER)], &slack, state_path.clone());
    *slack.fail.borrow_mut() = None;
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(reminders(&slack).len(), 2, "the failed try, then one for both requests");
    assert_eq!(requests(), 0);

    std::fs::write(world.dir.join("state/bump/broken.json"), "{").unwrap();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(requests(), 0, "one that does not parse is dropped");
    assert!(world.log().contains("ignored a bump request that does not parse"));
}

fn world_post() -> Post {
    serde_json::from_value(serde_json::json!({
        "session": "/s", "ask": "d1", "kind": "decision", "route": "studio", "profile": "studio", "channel": "C0TEST0001",
        "owner": OWNER, "ts": "1790000000.000001", "posted_at": "2026-12-30T12:00:00Z", "shown": ""
    }))
    .unwrap()
}

#[test]
fn a_reminder_is_due_only_past_its_times_and_under_its_count() {
    let remind = crate::cli::config::SlackRemind::default();
    let at = |t: &str| chrono::DateTime::parse_from_rfc3339(t).unwrap().with_timezone(&chrono::Utc);
    let t = |h| chrono::NaiveTime::from_hms_opt(h, 0, 0).unwrap();
    let mut post = world_post();
    assert!(!remind_due(&post, &remind, at("2026-12-30T14:59:00Z"), t(12)));
    assert!(remind_due(&post, &remind, at("2026-12-30T15:00:00Z"), t(12)));
    assert!(!remind_due(&post, &remind, at("2026-12-30T15:00:00Z"), t(22)));
    post.reminded_at = Some("2026-12-30T13:00:00Z".into());
    assert!(!remind_due(&post, &remind, at("2026-12-31T12:59:00Z"), t(12)), "a bump an hour in puts the next a day after it");
    assert!(remind_due(&post, &remind, at("2026-12-31T13:00:00Z"), t(12)));
    assert!(!remind_due(&post, &remind, at("2027-01-06T12:00:00Z"), t(12)), "not of a post a week old");
    post.reminders = 3;
    assert!(!remind_due(&post, &remind, at("2027-01-05T13:00:00Z"), t(12)));
}

#[test]
fn a_reply_that_opens_by_addressing_someone_is_no_answer() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Accept a customer-installed kind?", &["Yes", "No"]);
    engine.tick(&world.host, chrono::Utc::now());
    *slack.replies.borrow_mut() = vec![said("1790000200.000001", OWNER, "@Some Teammate thoughts on this ?")];
    world.read_all(&mut engine);
    world.read_all(&mut engine);
    assert!(world.ask(&ask.id).is_open(), "a question to a teammate leaves the decision open");

    slack.replies.borrow_mut().push(said("1790000300.000001", OWNER, "1"));
    world.read_all(&mut engine);
    world.read_all(&mut engine);
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Yes"));
}

#[test]
fn only_a_mention_that_opens_the_reply_addresses_someone() {
    assert!(addresses_someone("@Some Teammate thoughts?"));
    assert!(addresses_someone("  @Some Teammate thoughts?"));
    assert!(addresses_someone("<@U0TEAM0001> thoughts?"));
    assert!(!addresses_someone("1, as @Some Teammate says"));
    assert!(!addresses_someone("no, ask me@example.com first"));
}

#[test]
fn a_mention_first_reply_neither_denies_an_approval_nor_stops_a_teammates_answer() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let approval = world.approval("make deploy");
    engine.tick(&world.host, chrono::Utc::now());
    *slack.replies.borrow_mut() = vec![said("1790000200.000001", OWNER, "@Some Teammate is uat ready for this?")];
    world.read_all(&mut engine);
    world.read_all(&mut engine);
    assert!(world.ask(&approval.id).is_open(), "the owner asking someone does not deny it");

    let asked = world.add_asked("Keep your hand edit?", &["Keep", "Revert"]);
    engine.tick(&world.host, chrono::Utc::now());
    *slack.replies.borrow_mut() = vec![said("1790000300.000001", DANA, "@Owner 1")];
    world.read_all(&mut engine);
    world.read_all(&mut engine);
    assert_eq!(world.ask(&asked.id).answer.as_deref(), Some("@Owner 1"), "a teammate's reply is not checked for a mention: it answers");
}

// --- Decisions a teammate answers on GitHub ------------------------------------

/// GitHub as `on_github::Reader` reads it: the reviews or approvals it
/// lists, as of now, and how many times it was read.
#[derive(Default)]
struct FakeGithub {
    listed: std::sync::Arc<std::sync::Mutex<serde_json::Value>>,
    reads: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl crate::cli::on_github::Reader for FakeGithub {
    fn pin(&self, _target: &crate::cli::on_github::Target) -> Result<crate::cli::on_github::OnGithub, String> {
        unreachable!("pinned when the decision is added")
    }
    fn listed(&self, _on: &crate::cli::on_github::OnGithub) -> Result<serde_json::Value, String> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(self.listed.lock().unwrap().clone())
    }
}

const PINNED: &str = "1111111111111111111111111111111111111111";

impl World {
    /// A decision asked of Dana to approve a pull request on GitHub.
    fn add_on_github(&self, title: &str) -> Ask {
        let fields = asks::Fields {
            asked: vec![asks::Asked { id: DANA.into(), name: "Dana".into() }],
            on_github: Some(crate::cli::on_github::OnGithub::Review { owner: "owner".into(), repo: "app".into(), number: 12, sha: PINNED.into() }),
            ..Default::default()
        };
        asks::add(Path::new(&self.session), AskKind::Decision, title, fields).unwrap().0
    }
    /// The engine, with Dana's GitHub login listed and GitHub faked.
    fn engine_on_github<'a>(&self, slack: &'a FakeSlack) -> (Engine<&'a FakeSlack>, std::sync::Arc<std::sync::Mutex<serde_json::Value>>, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let mut engine = self.engine(slack);
        engine.routes[0].people[0].github = Some("dana-gh".into());
        let github = FakeGithub { listed: std::sync::Arc::new(std::sync::Mutex::new(serde_json::json!([]))), ..Default::default() };
        let (listed, reads) = (github.listed.clone(), github.reads.clone());
        engine.github = Box::new(github);
        (engine, listed, reads)
    }
}

fn github_fixture(name: &str) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(format!("{}/tests/fixtures/github/{}", env!("CARGO_MANIFEST_DIR"), name)).unwrap()).unwrap()
}

#[test]
fn an_approval_on_github_by_the_person_asked_answers_the_decision() {
    let world = World::new();
    let slack = FakeSlack::default();
    let (mut engine, listed, reads) = world.engine_on_github(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add_on_github("Approve my change to the parser?");
    engine.tick(&world.host, chrono::Utc::now());
    let ts = world.state().posts[0].ts.clone();
    assert!(slack.text(&ts).contains("Approve on GitHub under your own login: <https://github.com/owner/app/pull/12/files|owner/app#12>"), "the card says where: {}", slack.text(&ts));
    world.read_all(&mut engine);
    assert!(world.ask(&ask.id).is_open(), "nothing approved yet");
    let before = reads.load(std::sync::atomic::Ordering::SeqCst);
    assert!(before >= 1, "GitHub is read with the thread");

    *listed.lock().unwrap() = github_fixture("pull-reviews.json");
    world.host.waits.set(true);
    world.read_all(&mut engine);
    engine.tick(&world.host, chrono::Utc::now());
    let answered = world.ask(&ask.id);
    let link = "https://github.com/owner/app/pull/12#pullrequestreview-6531929902";
    assert_eq!(answered.answer.as_deref(), Some("Approved on GitHub at 111111111111"));
    assert_eq!(answered.closed_by.as_deref(), Some("github"));
    assert_eq!(answered.source, Some(format!("github:dana-gh {}", link)));
    assert_eq!(answered.answered_by.as_ref().map(|a| a.id.as_str()), Some(DANA));
    assert!(slack.text(&ts).contains("Answered by <@U0DANA0001> on GitHub"), "{}", slack.text(&ts));
    assert_eq!(
        world.sent(),
        vec![format!(
            "Decision on: Approve my change to the parser?\nDana's answer on GitHub (login dana-gh, Slack user {}), whom you asked: Approved on GitHub at 111111111111\n\nThis is Dana's own act on GitHub and answers only this question. It is not the user's answer, and not their go-ahead for anything else: a merge, release or deploy still needs the user. (From github:dana-gh {}; recorded with `twapp decision`.)",
            DANA, link
        )]
    );
}

#[test]
fn an_approval_by_someone_not_asked_or_not_listed_answers_nothing() {
    let world = World::new();
    let slack = FakeSlack::default();
    let (mut engine, listed, _) = world.engine_on_github(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add_on_github("Approve my change to the parser?");
    engine.tick(&world.host, chrono::Utc::now());
    // Sam approved, but the decision asks only Dana.
    *listed.lock().unwrap() = serde_json::json!([{"user": {"login": "sam-gh"}, "state": "APPROVED", "commit_id": PINNED, "body": "", "html_url": "u"}]);
    world.read_all(&mut engine);
    assert!(world.ask(&ask.id).is_open());
    // Dana approved, but the route no longer gives her GitHub login.
    *listed.lock().unwrap() = github_fixture("pull-reviews.json");
    engine.routes[0].people[0].github = None;
    world.read_all(&mut engine);
    assert!(world.ask(&ask.id).is_open(), "a login the user did not list is nobody's");
}

#[test]
fn an_option_that_asks_for_words_is_known_by_its_wording() {
    for asks in ["Adjust (say what)", "Change it (say how)", "Other", "Other (explain)", "Something else", "Redo (describe the shape)", "Fix it (Tell me what)"] {
        assert!(wants_words(asks), "{}", asks);
    }
    for plain in ["Keep", "Approve", "Large", "Others can wait", "Say yes", "Approve (details in context)", "Ship it (tell the team)", "Skip (write later)", "Explain it later"] {
        assert!(!wants_words(plain), "{}", plain);
    }
}

/// A decision posted with buttons, and a click on one of its options.
fn posted_with_buttons(world: &World, slack: &FakeSlack, engine: &mut Engine<&FakeSlack>, title: &str, options: &[&str]) -> (Ask, Post) {
    let ask = world.add(AskKind::Decision, title, options);
    engine.tick(&world.host, chrono::Utc::now());
    let post = world.state().posts.into_iter().find(|p| p.ask == ask.id).unwrap();
    let _ = slack;
    (ask, post)
}

fn click_on(post: &Post, n: usize, option: &str) -> Click {
    Click { at: "1790000100.000001".into(), channel: "C0TEST0001".into(), message: post.ts.clone(), user: OWNER.into(), action: format!("twapp_pick_{}", n), value: option_key(option) }
}

#[test]
fn a_choice_that_asks_for_words_waits_for_them_in_the_thread() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let (ask, post) = posted_with_buttons(&world, &slack, &mut engine, "Is the mascot right?", &["Keep", "Adjust (say what)"]);
    *slack.clicks.borrow_mut() = Some(vec![click_on(&post, 2, "Adjust (say what)")]);
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open(), "held for the words");
    assert!(slack.calls.borrow().iter().any(|c| c.starts_with(&format!("reply C0TEST0001 {} You chose \u{201c}Adjust (say what)\u{201d}: say what", post.ts))), "{:?}", slack.calls.borrow());
    assert!(world.state().posts[0].held.is_some());

    *slack.replies.borrow_mut() = vec![Reply { ts: "1790000200.000001".into(), user: OWNER.into(), text: "make the border thinner".into() }];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    let answered = world.ask(&ask.id);
    assert_eq!(answered.answer.as_deref(), Some("Adjust (say what): make the border thinner"));
    assert!(world.state().posts[0].held.is_none());
}

#[test]
fn a_choice_that_asks_for_words_goes_on_alone_when_none_come() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let (ask, post) = posted_with_buttons(&world, &slack, &mut engine, "Is the mascot right?", &["Keep", "Adjust (say what)"]);
    *slack.clicks.borrow_mut() = Some(vec![click_on(&post, 2, "Adjust (say what)")]);
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now() + chrono::Duration::minutes(5));
    assert!(world.ask(&ask.id).is_open());
    engine.tick(&world.host, chrono::Utc::now() + HOLD_FOR + chrono::Duration::minutes(1));
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Adjust (say what)"));
    assert!(world.log().contains("no words came for"), "{}", world.log());
}

/// A top-level post by `user` in the route's channel, a few seconds from now.
fn in_channel(slack: &FakeSlack, secs: i64, user: &str, text: &str) -> String {
    let ts = format!("{}.000100", chrono::Utc::now().timestamp() + secs);
    slack.channel.borrow_mut().get_or_insert_with(Vec::new).push(Reply { ts: ts.clone(), user: user.into(), text: text.into() });
    ts
}

#[test]
fn the_owners_post_in_the_channel_carries_the_words_of_a_held_choice() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    *slack.channel.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let (ask, post) = posted_with_buttons(&world, &slack, &mut engine, "Is the mascot right?", &["Keep", "Adjust (say what)"]);
    *slack.clicks.borrow_mut() = Some(vec![click_on(&post, 2, "Adjust (say what)")]);
    engine.tick(&world.host, chrono::Utc::now());
    in_channel(&slack, 5, "U0OTHER001", "not the owner");
    let ts = in_channel(&slack, 6, OWNER, "Is the border too thick? The title still sits too low");
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Adjust (say what): Is the border too thick? The title still sits too low"));
    assert!(slack.calls.borrow().iter().any(|c| c.starts_with(&format!("reply C0TEST0001 {} Taken as your answer to", ts))), "{:?}", slack.calls.borrow());
}

#[test]
fn the_owners_post_in_the_channel_answers_the_one_open_card_or_follows_the_one_just_answered() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.channel.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let (ask, _) = posted_with_buttons(&world, &slack, &mut engine, "Which font?", &["Small", "Large"]);
    in_channel(&slack, 5, OWNER, "2");
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Large"));

    // Answered a moment ago: a later post is a later reply on it.
    in_channel(&slack, 10, OWNER, "and make it bold");
    engine.channel_read.clear();
    world.host.waits.set(true);
    engine.tick(&world.host, chrono::Utc::now());
    engine.tick(&world.host, chrono::Utc::now());
    let sent: Vec<String> = world.host.sent.borrow().iter().map(|(_, t)| t.clone()).collect();
    assert!(sent.iter().any(|t| t.contains("and make it bold")), "{:?}", sent);
    assert_eq!(world.ask(&ask.id).later_replies.len(), 1);
}

#[test]
fn with_several_cards_near_the_posts_thread_asks_which_and_the_number_decides() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.channel.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let (first, _) = posted_with_buttons(&world, &slack, &mut engine, "Which font?", &["Small", "Large"]);
    let (second, _) = posted_with_buttons(&world, &slack, &mut engine, "Which colour?", &["Red", "Blue"]);
    let ts = in_channel(&slack, 5, OWNER, "Blue");
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    let asked = slack.calls.borrow().iter().find(|c| c.starts_with(&format!("reply C0TEST0001 {} Which card is this for?", ts))).cloned().expect("asked which");
    assert!(asked.contains("*1.* clock work: Which colour?") && asked.contains("*2.* clock work: Which font?"), "{}", asked);
    assert!(world.ask(&first.id).is_open() && world.ask(&second.id).is_open());
    assert_eq!(world.state().loose.len(), 1);

    *slack.replies.borrow_mut() = vec![Reply { ts: format!("{}.000200", chrono::Utc::now().timestamp() + 7), user: OWNER.into(), text: "1".into() }];
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.ask(&second.id).answer.as_deref(), Some("Blue"));
    assert!(world.ask(&first.id).is_open());
    assert!(world.state().loose.is_empty());
}

#[test]
fn a_post_near_no_card_is_told_so_and_twapps_first_read_starts_from_now() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.channel.borrow_mut() = Some(vec![Reply { ts: "1790000000.000050".into(), user: OWNER.into(), text: "written before twapp read the channel".into() }]);
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ts = in_channel(&slack, 5, OWNER, "hello?");
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    let replies: Vec<String> = slack.calls.borrow().iter().filter(|c| c.starts_with("reply")).cloned().collect();
    assert_eq!(replies.len(), 1, "{:?}", replies);
    assert!(replies[0].starts_with(&format!("reply C0TEST0001 {} twapp could not tell which card this is for", ts)));
}

#[test]
fn a_which_card_reply_is_a_number_in_range_or_a_skip() {
    for (reply, count, n) in [("1", 3, Some(1)), (" 3. ", 3, Some(3)), ("4", 3, None), ("0", 3, None), ("two", 3, None), ("1 and 2", 3, None)] {
        assert_eq!(loose::number(reply, count), n, "{}", reply);
    }
    for (reply, skips) in [("skip", true), ("Skip.", true), ("none", true), ("neither", true), ("2", false), ("skip it maybe", false)] {
        assert_eq!(loose::skips(reply), skips, "{}", reply);
    }
}

#[test]
fn a_channel_that_cannot_be_read_is_logged_once_and_read_again_without_failing_the_route() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.channel.borrow_mut() = Some(Vec::new());
    *slack.fail_history.borrow_mut() = Some(CallError::Failed("slck messages history printed no table: slck 4.0.109 or later is needed".into()));
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    for _ in 0..2 {
        engine.channel_read.clear();
        engine.tick(&world.host, chrono::Utc::now());
    }
    let reads = slack.calls.borrow().iter().filter(|c| c.starts_with("history")).count();
    assert_eq!(reads, 2, "read again");
    assert_eq!(world.log().matches("reading the channel for the owner's own posts failed").count(), 1, "{}", world.log());
    assert!(world.state().routes["studio"].error.is_none(), "the route goes on");

    *slack.fail_history.borrow_mut() = Some(CallError::Hung("slck gave no answer in 30 s".into()));
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.state().routes["studio"].error.is_some(), "a call that hung fails the route");
}

#[test]
fn a_held_card_takes_a_channel_post_before_another_open_card() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    *slack.channel.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let (held, post) = posted_with_buttons(&world, &slack, &mut engine, "Is the mascot right?", &["Keep", "Adjust (say what)"]);
    let (other, _) = posted_with_buttons(&world, &slack, &mut engine, "Which font?", &["Small", "Large"]);
    *slack.clicks.borrow_mut() = Some(vec![click_on(&post, 2, "Adjust (say what)")]);
    engine.tick(&world.host, chrono::Utc::now());
    in_channel(&slack, 5, OWNER, "a rounder face");
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.ask(&held.id).answer.as_deref(), Some("Adjust (say what): a rounder face"));
    assert!(world.ask(&other.id).is_open());
}

#[test]
fn a_which_card_question_takes_skip_and_asks_again_after_anything_else() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.channel.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let (first, _) = posted_with_buttons(&world, &slack, &mut engine, "Which font?", &["Small", "Large"]);
    let (second, _) = posted_with_buttons(&world, &slack, &mut engine, "Which colour?", &["Red", "Blue"]);
    let ts = in_channel(&slack, 5, OWNER, "hmm");
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    let base = chrono::Utc::now().timestamp();
    *slack.replies.borrow_mut() = vec![Reply { ts: format!("{}.000200", base + 7), user: OWNER.into(), text: "the second".into() }];
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(slack.calls.borrow().iter().any(|c| c == &format!("reply C0TEST0001 {} Reply with a number from 1 to 2, or `skip`.", ts)));
    assert_eq!(world.state().loose.len(), 1, "still asking");
    slack.replies.borrow_mut().push(Reply { ts: format!("{}.000300", base + 8), user: OWNER.into(), text: "skip".into() });
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(slack.calls.borrow().iter().any(|c| c == &format!("reply C0TEST0001 {} Left it; no session gets this.", ts)));
    assert!(world.state().loose.is_empty());
    assert!(world.ask(&first.id).is_open() && world.ask(&second.id).is_open());
}

#[test]
fn a_notice_that_cannot_be_posted_never_applies_a_post_twice() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.channel.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let (ask, _) = posted_with_buttons(&world, &slack, &mut engine, "Which font?", &["Small", "Large"]);
    let ts = in_channel(&slack, 5, OWNER, "2");
    *slack.fail_on.borrow_mut() = Some(format!("reply C0TEST0001 {}", ts));
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages send exited with 1: ratelimited".into()));
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Large"));
    *slack.fail.borrow_mut() = None;
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).later_replies.is_empty(), "not taken again as a later reply");
    assert!(world.log().contains("telling the thread of the owner's post"), "{}", world.log());
}

#[test]
fn a_route_whose_requests_channel_is_its_own_leaves_the_channel_to_requests() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.channel.borrow_mut() = Some(Vec::new());
    let mut shared = route("studio", "C0TEST0001", OWNER);
    shared.requests = Some(crate::cli::config::SlackRequests { channel: "C0TEST0001".into(), channel_name: None, model: None });
    let mut engine = Engine::new(vec![shared], &slack, world.dir.join("state/state.json"));
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    in_channel(&slack, 5, OWNER, "2");
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open());
    assert!(!slack.calls.borrow().iter().any(|c| c.starts_with("history")));
}

#[test]
fn a_post_whose_link_keeps_failing_is_passed_over_and_the_next_one_is_read() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.channel.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let (ask, _) = posted_with_buttons(&world, &slack, &mut engine, "Which font?", &["Small", "Large"]);
    let stuck = in_channel(&slack, 5, OWNER, "1");
    in_channel(&slack, 6, OWNER, "2");
    *slack.fail_on.borrow_mut() = Some(format!("permalink C0TEST0001 {}", stuck));
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages permalink exited with 1: ratelimited".into()));
    for _ in 0..3 {
        engine.channel_read.clear();
        engine.tick(&world.host, chrono::Utc::now());
    }
    assert!(world.log().contains(&format!("passed over the owner's post at {} after 3 failed tries", stuck)), "{}", world.log());
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Large"), "the post after it is read");
}

#[test]
fn a_notice_that_hangs_fails_the_route_without_applying_the_post_again() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.channel.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let (ask, _) = posted_with_buttons(&world, &slack, &mut engine, "Which font?", &["Small", "Large"]);
    let ts = in_channel(&slack, 5, OWNER, "2");
    *slack.fail_on.borrow_mut() = Some(format!("reply C0TEST0001 {}", ts));
    *slack.fail.borrow_mut() = Some(CallError::Hung("slck gave no answer in 30 s".into()));
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Large"));
    let state = world.state();
    assert!(state.routes["studio"].error.is_some(), "the route backs off");
    assert_eq!(state.routes["studio"].read_until.as_deref(), Some(ts.as_str()), "the post is read");
}

#[test]
fn a_question_whose_post_is_gone_is_dropped_and_the_next_is_still_read() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.channel.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    posted_with_buttons(&world, &slack, &mut engine, "Which font?", &["Small", "Large"]);
    let (colour, _) = posted_with_buttons(&world, &slack, &mut engine, "Which colour?", &["Red", "Blue"]);
    let gone = in_channel(&slack, 5, OWNER, "deleted soon");
    in_channel(&slack, 6, OWNER, "Blue");
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.state().loose.len(), 2);
    *slack.fail_on.borrow_mut() = Some(format!("replies C0TEST0001 {}", gone));
    *slack.fail.borrow_mut() = Some(CallError::Failed("slck messages thread exited with 1: thread_not_found".into()));
    *slack.replies.borrow_mut() = vec![Reply { ts: format!("{}.000200", chrono::Utc::now().timestamp() + 7), user: OWNER.into(), text: "1".into() }];
    engine.channel_read.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.state().loose.is_empty());
    assert_eq!(world.ask(&colour.id).answer.as_deref(), Some("Blue"));
}

fn ago(seconds: i64) -> String {
    format!("{}.000001", chrono::Utc::now().timestamp() - seconds)
}

#[test]
fn replies_written_close_together_are_one_answer_once_the_owner_pauses() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Final for the first three stories?", &["Yes", "Adjust (say what)"]);
    engine.tick(&world.host, chrono::Utc::now());

    // Still writing: nothing is recorded, and the thread is read again soon.
    *slack.replies.borrow_mut() = vec![said(&ago(50), OWNER, "His ears are not quite right"), said(&ago(5), OWNER, "And more fur at the sides")];
    world.read_all(&mut engine);
    assert!(world.ask(&ask.id).is_open());
    assert!(engine.urgent, "the next pass comes soon");
    assert!(!slack.calls.borrow().iter().any(|c| c.contains("Recorded for")));

    // A pause: both go as one answer, and a reply after a longer pause is a later note.
    *slack.replies.borrow_mut() = vec![said(&ago(400), OWNER, "His ears are not quite right"), said(&ago(340), OWNER, "And more fur at the sides"), said(&ago(200), OWNER, "Use the newer model")];
    world.read_all(&mut engine);
    world.read_all(&mut engine);
    let answered = world.ask(&ask.id);
    assert_eq!(answered.answer.as_deref(), Some("His ears are not quite right\n\nAnd more fur at the sides"));
    assert_eq!(answered.later_replies.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), vec!["Use the newer model"]);
}

#[test]
fn a_number_and_words_written_together_are_the_option_and_the_words() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());
    *slack.replies.borrow_mut() = vec![said(&ago(300), OWNER, "2"), said(&ago(280), OWNER, "bolder too")];
    world.read_all(&mut engine);
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Large\n\nbolder too"));
}

#[test]
fn a_choice_that_asks_for_words_takes_every_reply_written_together() {
    let world = World::new();
    let slack = FakeSlack::default();
    *slack.clicks.borrow_mut() = Some(Vec::new());
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let (ask, post) = posted_with_buttons(&world, &slack, &mut engine, "Is the mascot right?", &["Keep", "Adjust (say what)"]);
    *slack.clicks.borrow_mut() = Some(vec![click_on(&post, 2, "Adjust (say what)")]);
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open(), "held for the words");

    *slack.replies.borrow_mut() = vec![said(&ago(10), OWNER, "thinner border")];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert!(world.ask(&ask.id).is_open(), "gathering");
    assert!(world.log().contains("waiting for more replies on decision"), "{}", world.log());

    *slack.replies.borrow_mut() = vec![said(&ago(300), OWNER, "thinner border"), said(&ago(250), OWNER, "and a warmer red")];
    engine.polled.clear();
    engine.tick(&world.host, chrono::Utc::now());
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Adjust (say what): thinner border\n\nand a warmer red"));
}

#[test]
fn the_pause_is_timed_on_the_macs_clock_and_a_deleted_reply_ends_the_wait() {
    let world = World::new();
    let slack = FakeSlack::default();
    let mut engine = world.engine(&slack);
    engine.tick(&world.host, earlier());
    let ask = world.add(AskKind::Decision, "Which font?", &["Small", "Large"]);
    engine.tick(&world.host, chrono::Utc::now());

    // A reply Slack dates 10 seconds ago, first read now: waits.
    *slack.replies.borrow_mut() = vec![said(&ago(10), OWNER, "2")];
    world.read_all(&mut engine);
    assert!(world.ask(&ask.id).is_open() && engine.urgent);
    // The window has seen it for longer than the pause, though Slack's time
    // says it is newer (a clock behind Slack's): recorded.
    let key = engine.gathering.keys().next().cloned().unwrap();
    engine.gathering.get_mut(&key).unwrap().1 = Instant::now().checked_sub(Duration::from_secs(91)).unwrap();
    world.read_all(&mut engine);
    assert_eq!(world.ask(&ask.id).answer.as_deref(), Some("Large"));

    // Another decision: its reply is deleted while the window waits.
    let other = world.add(AskKind::Decision, "Which colour?", &["Red", "Blue"]);
    engine.tick(&world.host, chrono::Utc::now());
    *slack.replies.borrow_mut() = vec![said(&ago(5), OWNER, "1")];
    world.read_all(&mut engine);
    assert!(world.ask(&other.id).is_open() && engine.urgent);
    slack.replies.borrow_mut().clear();
    world.read_all(&mut engine);
    assert!(engine.gathering.is_empty() && !engine.urgent, "the wait ends with the reply");
    assert!(world.ask(&other.id).is_open());
}
