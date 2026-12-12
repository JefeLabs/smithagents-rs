//! Every region grows with the text scale: at the largest text size the
//! Settings pane offers (150%, through the real `set_appearance` path), each
//! piece of text lies inside the box drawn for it, nothing overlaps, and the
//! layout math the web engine relies on (the center rectangle, the status
//! bar's height) follows the same computed sizes.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use common::intents::intent;
use common::ui::{agent, fake_connection, open_shell_options};
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::base::{test_support, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, AppContext as _, Bounds, ElementId, Entity, Pixels, TestAppContext, WindowHandle,
};
use smithagents_app::layout_store::{status_bar_height, title_bar_height};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{ShellOptions, SETTINGS_PANEL};
use smithagents_app::shell_state::ShellState;
use smithagents_app::update::{UpdateState, Updater};
use smithagents_app::view_models::{center_rect, LeftPaneMode, StatusMessage};
use smithagents_app::views::agents::{
    agent_marker_id, agent_row_id, AGENT_CARD_ID, ROW_DETAIL_ID, STATUS_DOT_ID, SWATCH_ID,
};
use smithagents_app::views::center::CONTENT_ID;
use smithagents_app::views::settings::{
    picture_half_id, picture_part_id, PicturePart, THEME_OPTIONS_ID,
};
use smithagents_app::views::status_bar::{STATUS_BAR_ID, STATUS_TEXT_ID, STATUS_VERSION_ID};
use smithagents_app::views::tabs::tab_title_id;
use smithagents_app::views::title_bar::{TITLE_BAR_ID, TITLE_TEXT_ID, UPDATE_CHIP_ID};
use smithagents_center_host::PixelRect;
use smithagents_core::agent::Agent;
use smithagents_core::intent::{IntentState, Phase};
use smithagents_theme::tokens::Appearance;

/// The largest text scale the design tokens allow.
const LARGEST: f64 = 1.5;
/// The smallest text scale the design tokens allow.
const SMALLEST: f64 = 0.85;

/// Always finds an update, so the chip shows.
struct UpdateAvailable;

impl Updater for UpdateAvailable {
    fn check(&self) -> LocalBoxFuture<'static, UpdateState> {
        async {
            UpdateState::Available {
                version: "9.9.9".into(),
            }
        }
        .boxed_local()
    }

    fn install(&self, _: String) -> LocalBoxFuture<'static, Result<(), String>> {
        futures::future::pending().boxed_local()
    }
}

/// A connected model with `agents`, each of them open in a tab.
fn connected_with_tabs(agents: &[Agent]) -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: agents.to_vec(),
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model
}

/// Opens the shell with an update available, the tabs' connection faked
/// and `agents` open in tabs, then sets the text scale to `scale` through
/// the Settings path.
fn open_at(
    cx: &mut TestAppContext,
    agents: &[Agent],
    scale: f64,
) -> (WindowHandle<Root>, Entity<ShellState>) {
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: connected_with_tabs(agents),
            updater: Some(Rc::new(UpdateAvailable)),
            connection_info: Some(fake_connection()),
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        for agent in agents {
            state.dispatch(Action::OpenTab(agent.id), cx);
        }
        let mut settings = state.appearance_settings().clone();
        settings.text_scale = scale;
        state.set_appearance(settings, cx);
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        assert_eq!(
            window.rem_size(),
            px(16. * scale as f32),
            "the text scale reached the window"
        );
    })
    .unwrap();
    (window, state)
}

fn planets() -> Vec<Agent> {
    ["Mercury", "Venus", "Earth", "Mars"]
        .into_iter()
        .map(agent)
        .collect()
}

/// The text painted in the last frame inside the element `id`.
fn texts_within(window: &gpui_kit::Window, id: &ElementId) -> Vec<(String, Bounds<Pixels>)> {
    test_support::texts(window)
        .into_iter()
        .filter(|text| text.path().contains(id))
        .map(|text| (text.text().to_owned(), text.bounds()))
        .collect()
}

/// `inner` lies inside `outer`, edges included, with a little slack for
/// sub-pixel rounding.
fn assert_inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>, what: &str) {
    let slack = px(0.01);
    assert!(
        inner.top() >= outer.top() - slack
            && inner.bottom() <= outer.bottom() + slack
            && inner.left() >= outer.left() - slack
            && inner.right() <= outer.right() + slack,
        "{what}: {inner:?} is not inside {outer:?}"
    );
}

/// At `scale`, each agent row holds its name, its second line (Mercury's is
/// a title of 200 characters with no space) and its status dot; the second
/// line starts under the name; and no two rows overlap.
fn assert_agent_rows_hold_their_two_lines(cx: &mut TestAppContext, scale: f64) {
    let mut long = intent("long-title", IntentState::Sent, Phase::Review);
    long.content.title = "Wide".repeat(50);
    let mut agents = planets();
    agents[0].intent_id = Some(long.id);
    let (window, state) = open_at(cx, &agents, scale);
    state.update(cx, |state, cx| {
        state.dispatch(Action::IntentsLoaded(vec![long.clone()]), cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let mut rows = Vec::new();
        for agent in &agents {
            let id = agent_row_id(agent.id);
            let row = window.find(id.clone()).bounds();
            let texts = texts_within(window, &id);
            assert_eq!(texts.len(), 2, "name and second line: {texts:?}");
            for (text, bounds) in &texts {
                assert_inside(*bounds, row, text);
            }
            let name = texts[0].1;
            let detail = window.within(id.clone()).find(ROW_DETAIL_ID).bounds();
            assert!(
                (f32::from(detail.left()) - f32::from(name.left())).abs() <= 1.,
                "the second line {detail:?} starts under the name {name:?}"
            );
            let dot = window.within(id).find(STATUS_DOT_ID).bounds();
            assert_inside(dot, row, "status dot");
            rows.push(row);
        }
        let mercury = texts_within(window, &agent_row_id(agents[0].id));
        assert_eq!(mercury[1].0, long.content.title, "the title is drawn");
        // Same creation time: the list orders them by id, so by position here.
        rows.sort_by(|a, b| {
            a.top()
                .partial_cmp(&b.top())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for pair in rows.windows(2) {
            assert!(
                pair[0].bottom() <= pair[1].top(),
                "rows overlap: {:?} then {:?}",
                pair[0],
                pair[1]
            );
        }
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn agent_rows_hold_their_two_lines_and_never_overlap_at_the_largest_text(cx: &mut TestAppContext) {
    assert_agent_rows_hold_their_two_lines(cx, LARGEST);
}

#[gpui_kit::test]
fn agent_rows_hold_their_two_lines_at_the_smallest_text(cx: &mut TestAppContext) {
    assert_agent_rows_hold_their_two_lines(cx, SMALLEST);
}

/// At `scale`, the card of an agent on a branch of 200 characters, working
/// on an intent whose title is 200 characters with no space and whose
/// description is 5000 characters that begin with a word of 200, lies inside
/// the window and holds every text: the title two lines, the description
/// four, the branch's detail one.
fn assert_agent_card_holds_a_long_description(cx: &mut TestAppContext, scale: f64) {
    let mut long = intent("long-description", IntentState::Sent, Phase::Review);
    long.content.title = "Wide".repeat(50);
    let mut description = "Long".repeat(50);
    while description.len() < 5000 {
        description.push_str(" words");
    }
    description.truncate(5000);
    long.content.current_behavior = description;
    let mut agents = planets();
    agents[0].intent_id = Some(long.id);
    agents[0].branch = Some("Twig".repeat(50));
    let (window, state) = open_at(cx, &agents, scale);
    state.update(cx, |state, cx| {
        state.dispatch(Action::IntentsLoaded(vec![long.clone()]), cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.hover(agent_row_id(agents[0].id), cx);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let card = window
            .try_find(AGENT_CARD_ID)
            .unwrap_or_else(|| panic!("the card shows"))
            .bounds();
        let viewport = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        assert_inside(card, viewport, "the card");
        let texts = texts_within(window, &ElementId::from(AGENT_CARD_ID));
        for (text, bounds) in &texts {
            let start: String = text.chars().take(12).collect();
            assert_inside(*bounds, card, &start);
        }
        let find = |start: &str| {
            texts
                .iter()
                .find(|(text, _)| text.starts_with(start))
                .map(|(_, bounds)| *bounds)
                .unwrap_or_else(|| panic!("{start:?} is drawn in the card"))
        };
        // A detail's label is one line of the body's size; the description
        // fills four of them, then is cut.
        let line = find("Runtime").size.height;
        let body = find("LongLong");
        assert!(
            (f32::from(body.size.height) - f32::from(line) * 4.).abs() <= 0.5,
            "the description {body:?} is 4 lines of {line:?}"
        );
        // Every line of the card is as tall: the title fills two, then is cut.
        let title = find("WideWide");
        assert!(
            (f32::from(title.size.height) - f32::from(line) * 2.).abs() <= 0.5,
            "the title {title:?} is 2 lines of {line:?}"
        );
        // The branch's detail is cut to one line inside the card (checked
        // above with every text).
        let folder = find("Worktree · TwigTwig");
        assert!(
            (f32::from(folder.size.height) - f32::from(line)).abs() <= 0.5,
            "the folder {folder:?} is 1 line of {line:?}"
        );
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
}

#[gpui_kit::test]
fn an_agent_card_holds_a_long_description_at_the_largest_text(cx: &mut TestAppContext) {
    assert_agent_card_holds_a_long_description(cx, LARGEST);
}

#[gpui_kit::test]
fn an_agent_card_holds_a_long_description_at_the_smallest_text(cx: &mut TestAppContext) {
    assert_agent_card_holds_a_long_description(cx, SMALLEST);
}

#[gpui_kit::test]
fn compact_markers_hold_their_initials_at_the_largest_text(cx: &mut TestAppContext) {
    let agents = planets();
    let (window, state) = open_at(cx, &agents, LARGEST);
    state.update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        let mut markers = Vec::new();
        for agent in &agents {
            let id = agent_marker_id(agent.id);
            let marker = window.find(id.clone()).bounds();
            let swatch = window.within(id.clone()).find(SWATCH_ID).bounds();
            assert_inside(swatch, marker, "swatch");
            let texts = texts_within(window, &id);
            assert_eq!(texts.len(), 1, "the initial: {texts:?}");
            assert_inside(texts[0].1, swatch, &texts[0].0);
            markers.push(marker);
        }
        markers.sort_by(|a, b| a.top().partial_cmp(&b.top()).unwrap());
        for pair in markers.windows(2) {
            assert!(pair[0].bottom() <= pair[1].top(), "{pair:?}");
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_status_bar_holds_its_text_at_the_largest_text(cx: &mut TestAppContext) {
    let (window, state) = open_at(cx, &[], LARGEST);
    state.update(cx, |state, cx| {
        state.set_status(StatusMessage::error("Something went wrong"), cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let bar = window.find(STATUS_BAR_ID).bounds();
        assert_eq!(bar.size.height, status_bar_height(window.rem_size()));
        assert!(bar.size.height > px(24.), "the bar grew: {bar:?}");
        assert_eq!(bar.bottom(), window.viewport_size().height);
        assert_inside(window.find(STATUS_TEXT_ID).bounds(), bar, "message");
        assert_inside(window.find(STATUS_VERSION_ID).bounds(), bar, "version");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_title_bar_and_its_update_chip_hold_their_text_at_the_largest_text(cx: &mut TestAppContext) {
    let (window, _) = open_at(cx, &[], LARGEST);
    cx.update_window(window.into(), |_, window, _| {
        let bar = window.find(TITLE_BAR_ID).bounds();
        assert_eq!(bar.size.height, title_bar_height(window.rem_size()));
        assert!(bar.size.height > px(34.), "the bar grew: {bar:?}");
        assert_inside(window.find(TITLE_TEXT_ID).bounds(), bar, "title");
        let chip = window.find(UPDATE_CHIP_ID).bounds();
        assert_inside(chip, bar, "chip");
        let label = texts_within(window, &ElementId::from(UPDATE_CHIP_ID));
        assert_eq!(label.len(), 1, "{label:?}");
        assert_inside(label[0].1, chip, &label[0].0);
    })
    .unwrap();
}

#[gpui_kit::test]
fn tab_titles_fit_their_tabs_at_the_largest_text(cx: &mut TestAppContext) {
    let agents = planets();
    let (window, _) = open_at(cx, &agents, LARGEST);
    cx.update_window(window.into(), |_, window, _| {
        for (ix, agent) in agents.iter().enumerate() {
            let tab = window.within("center-tabs").find(ix).bounds();
            let title = window.find(tab_title_id(ix)).bounds();
            assert_inside(title, tab, &agent.name);
        }
    })
    .unwrap();
}

/// What the gallery's card `card` pictures the window with: System's two
/// halves, or each part of one window's picture.
fn picture_boxes(window: &mut gpui_kit::Window, card: &ElementId) -> Vec<Bounds<Pixels>> {
    let mut gallery = window.within(THEME_OPTIONS_ID);
    let card = gallery.within(card.clone());
    let halves: Vec<Bounds<Pixels>> = [Appearance::Light, Appearance::Dark]
        .into_iter()
        .filter_map(|half| card.try_find(picture_half_id(half)))
        .map(|half| half.bounds())
        .collect();
    if !halves.is_empty() {
        return halves;
    }
    PicturePart::ALL
        .into_iter()
        .filter_map(|part| card.try_find(picture_part_id(part)))
        .map(|part| part.bounds())
        .collect()
}

/// How far the test text system advances for each character, in ems: the
/// same in every font.
const TEST_ADVANCE_EM: f32 = 0.6;
/// The card names' size, in rems (`text_xs`).
const CARD_NAME_REM: f32 = 0.75;

/// Sets the text scale and the font through the Settings path, then draws.
fn choose_scale_and_font(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    state: &Entity<ShellState>,
    (scale, font): (f64, &str),
) {
    state.update(cx, |state, cx| {
        let mut settings = state.appearance_settings().clone();
        settings.text_scale = scale;
        settings.font = font.to_owned();
        state.set_appearance(settings, cx);
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window: {e}"));
}

/// Each card's name, the box the name is laid out in and the card's box, in
/// the gallery's order, after checking that each card holds its picture.
fn card_names(window: &mut gpui_kit::Window) -> Vec<(String, Bounds<Pixels>, Bounds<Pixels>)> {
    let gallery = ElementId::from(THEME_OPTIONS_ID);
    let mut names = Vec::new();
    for name in ["System", "Smith Light", "Smith Dark"] {
        let found = window.within(THEME_OPTIONS_ID).find_by_label(name);
        let Some(id) = found.path().last().cloned() else {
            panic!("the card {name} has an id");
        };
        let card = found.bounds();
        let picture = picture_boxes(window, &id);
        assert!(!picture.is_empty(), "{name}'s card holds a picture");
        for part in picture {
            assert_inside(part, card, &format!("{name}'s picture"));
        }
        let texts: Vec<(String, Bounds<Pixels>)> = test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&gallery) && text.path().contains(&id))
            .map(|text| (text.text().to_owned(), text.bounds()))
            .collect();
        let [(text, bounds)] = texts.as_slice() else {
            panic!("the card {name} shows its name once: {texts:?}");
        };
        assert_eq!(text, name);
        names.push((text.clone(), *bounds, card));
    }
    names
}

#[gpui_kit::test]
fn the_theme_cards_show_their_whole_names_in_both_fonts(cx: &mut TestAppContext) {
    let (window, state) = open_at(cx, &[], 1.0);
    for scale in [1.0, LARGEST] {
        for font in ["system", "mono"] {
            choose_scale_and_font(cx, window, &state, (scale, font));
            cx.update_window(window.into(), |_, window, _| {
                let what = format!("{font} at {scale}");
                let panel = window.find(SETTINGS_PANEL).bounds();
                let font_size = window.rem_size() * CARD_NAME_REM;
                let names = card_names(window);
                let run = |name: &str| font_size * (TEST_ADVANCE_EM * name.chars().count() as f32);
                // System's short name fits one line: the line's height.
                let (system, system_bounds, _) = &names[0];
                assert!(run(system) < system_bounds.size.width, "{what}: {system}");
                let line = system_bounds.size.height;
                for (name, bounds, card) in &names {
                    // A cut name keeps one line; a whole one takes as many
                    // lines as its run needs at the name's width, two at most.
                    let lines = ((run(name) - px(0.5)) / bounds.size.width).ceil().max(1.);
                    assert!(
                        bounds.size.height >= line * lines - px(0.5),
                        "{what}: {name} shows whole on {lines} lines: {bounds:?}"
                    );
                    assert!(
                        bounds.size.height <= line * 2. + px(0.5),
                        "{what}: {name} takes two lines at most: {bounds:?}"
                    );
                    assert_inside(*card, panel, &format!("{what}: {name}'s card"));
                }
                for (ix, (_, _, card)) in names.iter().enumerate() {
                    for (_, _, other) in &names[ix + 1..] {
                        assert!(
                            !card.intersects(other),
                            "{what}: {card:?} overlaps {other:?}"
                        );
                    }
                }
            })
            .unwrap_or_else(|e| panic!("the window: {e}"));
        }
    }
}

#[gpui_kit::test]
fn the_center_rect_is_the_content_area_at_the_largest_text(cx: &mut TestAppContext) {
    let agents = planets();
    let (window, state) = open_at(cx, &agents, LARGEST);
    let seen: Rc<RefCell<Vec<PixelRect>>> = Rc::default();
    state.update(cx, |state, cx| {
        let seen = seen.clone();
        state.set_center_bounds_listener(move |rect, _| seen.borrow_mut().push(rect), cx);
    });
    cx.run_until_parked();
    let mut expected = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let content = window.find(CONTENT_ID).bounds();
        let title = window.find(TITLE_BAR_ID).bounds();
        let bar = window.find(STATUS_BAR_ID).bounds();
        assert!(content.top() >= title.bottom());
        assert_eq!(
            content.bottom(),
            window.viewport_size().height - status_bar_height(window.rem_size()),
            "the content ends at the status bar's top"
        );
        assert_eq!(content.bottom(), bar.top());
        expected = Some(center_rect(
            content.origin.x.into(),
            content.origin.y.into(),
            content.size.width.into(),
            content.size.height.into(),
            window.scale_factor(),
        ));
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(seen.borrow().last().copied(), expected);
}
