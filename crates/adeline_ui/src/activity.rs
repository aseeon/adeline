//! The agent activity pane: what the open chat's agent did, a line per step,
//! with the chat's numbers level with the composer. The jump-to-latest
//! buttons over the chat and the list sit 0.5rem above both.
use super::*;
use crate::chat::{agent_mark, message_time, tokens, tool_icon};
use crate::panes::dp;
use adeline_core::conversation::MessageRole;
use gpui_kit::component::{
    ActiveTheme as _, Selectable as _, Sizable as _, button::ButtonVariants as _,
    scroll::Scrollbar, tooltip::Tooltip,
};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const ROW_HEIGHT: f32 = 28.;

pub(super) struct ActivityPanel {
    expanded: HashSet<String>,
    pub(super) lit: Option<usize>,
    hovered: Option<String>,
    scroll: ListState,
    thread: String,
    entries: Vec<Entry>,
    following: bool,
    typography: fonts::Typography,
}

impl Default for ActivityPanel {
    fn default() -> Self {
        Self {
            expanded: HashSet::new(),
            lit: None,
            hovered: None,
            scroll: ListState::new(0, ListAlignment::Top, px(100.)),
            thread: String::new(),
            entries: Vec::new(),
            following: false,
            typography: fonts::typography(),
        }
    }
}

impl ActivityPanel {
    fn sync(&mut self, thread: &str, entries: &[Entry], following: bool) {
        let previous = self.entries.len();
        let count = entries.len();
        let changed = self.thread != thread;
        let typography = fonts::typography();
        if changed {
            thread.clone_into(&mut self.thread);
            self.scroll.reset_with_uniform_height(count, dp(ROW_HEIGHT));
        } else {
            let start = self
                .entries
                .iter()
                .zip(entries)
                .position(|(old, new)| !old.same_row(new))
                .unwrap_or(previous.min(count));
            if start < previous.max(count) {
                self.scroll.splice(start..previous, count - start);
            }
            if self.typography != typography {
                self.scroll.remeasure();
            }
        }
        self.typography = typography;
        entries.clone_into(&mut self.entries);
        if following && (changed || count != previous || !self.following) {
            self.scroll.set_follow_mode(FollowMode::Tail);
        } else if !following && self.following {
            self.scroll.set_follow_mode(FollowMode::Normal);
        }
        self.following = following;
    }

    pub(super) fn reset(&mut self) {
        self.expanded.clear();
        self.thread.clear();
        self.lit = None;
        self.hovered = None;
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Entry {
    Turn { number: usize, message: usize },
    Prompt(usize),
    Reply { message: usize, range: Range<usize> },
    Call(usize),
}

impl Entry {
    fn same_row(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Reply { message, range },
                Self::Reply {
                    message: m,
                    range: r,
                },
            ) => message == m && range.start == r.start,
            _ => self == other,
        }
    }
}

fn push_reply(entries: &mut Vec<Entry>, thread: &Thread, message: usize, from: usize, to: usize) {
    let text = &thread.messages[message].text;
    let range = from.min(text.len())..to.min(text.len());
    if text
        .get(range.clone())
        .is_some_and(|part| !part.trim().is_empty())
    {
        entries.push(Entry::Reply { message, range });
    }
}

fn timeline(thread: &Thread) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut calls = HashMap::<_, Vec<usize>>::new();
    for (ix, call) in thread.activity.iter().enumerate() {
        calls.entry(call.turn).or_default().push(ix);
    }
    let prompts: Vec<usize> = (0..thread.messages.len())
        .filter(|&i| thread.messages[i].role == MessageRole::User)
        .collect();
    let first = prompts.first().copied().unwrap_or(thread.messages.len());
    for message in (0..first).filter(|&i| thread.messages[i].role == MessageRole::Assistant) {
        push_reply(&mut entries, thread, message, 0, usize::MAX);
    }
    for (n, &prompt) in prompts.iter().enumerate() {
        let end = prompts.get(n + 1).copied().unwrap_or(thread.messages.len());
        entries.push(Entry::Turn {
            number: n + 1,
            message: prompt,
        });
        entries.push(Entry::Prompt(prompt));
        let mut replies =
            (prompt + 1..end).filter(|&i| thread.messages[i].role == MessageRole::Assistant);
        let reply = replies.next();
        let mut written = 0;
        for ix in calls.remove(&Some(prompt)).unwrap_or_default() {
            let call = &thread.activity[ix];
            if let Some(reply) = reply
                && call.kind.starts_with("tool:")
            {
                push_reply(&mut entries, thread, reply, written, call.after_text);
                written = written.max(call.after_text);
            }
            entries.push(Entry::Call(ix));
        }
        if let Some(reply) = reply {
            push_reply(&mut entries, thread, reply, written, usize::MAX);
        }
        for reply in replies {
            push_reply(&mut entries, thread, reply, 0, usize::MAX);
        }
    }
    entries.extend(
        calls
            .remove(&None)
            .unwrap_or_default()
            .into_iter()
            .map(Entry::Call),
    );
    entries
}

fn duration(ms: u64) -> String {
    if ms < 100 {
        "<0.1s".into()
    } else if ms < 59_950 {
        format!("{:.1}s", ms as f64 / 1000.)
    } else if ms < 3_600_000 {
        let ms = ms.max(60_000);
        format!("{}m {:02}s", ms / 60_000, ms / 1000 % 60)
    } else {
        format!("{}h {:02}m", ms / 3_600_000, ms / 60_000 % 60)
    }
}

pub(super) fn clock(ms: u64) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map_or_default(|at| {
            at.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%-I:%M:%S %p")
                .to_string()
        })
}

fn first_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
}

pub(super) fn excerpt(text: &str, lines: usize, chars: usize) -> String {
    let text = text.trim();
    let mut kept = text.lines().take(lines).collect::<Vec<_>>().join("\n");
    let mut cut = text.lines().nth(lines).is_some();
    if kept.chars().count() > chars {
        kept = kept.chars().take(chars).collect();
        cut = true;
    }
    if cut {
        kept.push('…');
    }
    kept
}

fn token_estimate(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

fn outcome(call: &Activity) -> String {
    if call.kind == "error" {
        return "Error".into();
    }
    if call.running {
        return "Running".into();
    }
    let failed = call.status == conversation::ToolStatus::Failed;
    match call.duration_ms() {
        Some(ms) if failed => format!("Failed after {}", duration(ms)),
        Some(ms) => format!("Completed in {}", duration(ms)),
        None if failed => "Failed".into(),
        None => "Completed".into(),
    }
}

#[derive(Clone)]
struct Card {
    text: String,
    meta: String,
    preview: Option<String>,
}

struct Detail {
    facts: Vec<(&'static str, String)>,
    text: Option<String>,
    output: Option<String>,
    message: Option<(usize, bool)>,
    copy: Option<(&'static str, String)>,
}

type LazyDetail<'a> = Box<dyn FnOnce() -> Detail + 'a>;

struct RowParts<'a> {
    key: String,
    glyph: AnyElement,
    label: String,
    color: Hsla,
    lit: usize,
    card: Card,
    detail: LazyDetail<'a>,
}

fn card_tooltip(card: Card, mono: SharedString, window: &mut Window, cx: &mut App) -> AnyView {
    Tooltip::element(move |_, cx| {
        let theme = cx.theme();
        col()
            .max_w(rems(20.))
            .py_1()
            .gap_1()
            .whitespace_normal()
            .child(
                div()
                    .text_color(theme.popover_foreground)
                    .child(card.text.clone()),
            )
            .child(
                div()
                    .text_size(dp(theme::T_CAPTION))
                    .text_color(theme.muted_foreground)
                    .child(card.meta.clone()),
            )
            .when_some(card.preview.clone(), |card, preview| {
                card.child(
                    div()
                        .font_family(mono.clone())
                        .text_size(dp(theme::T_CAPTION))
                        .text_color(theme.muted_foreground)
                        .child(preview),
                )
            })
    })
    .build(window, cx)
}

pub(super) fn jump_to_latest(id: &'static str, cx: &Context<Adeline>) -> impl IntoElement {
    let theme = cx.theme();
    div().occlude().child(
        Button::new(id)
            .icon(Icon::default().path("caret-double-down.svg"))
            .accessibility_label("Jump to latest")
            .tooltip("Jump to latest")
            .rounded_full()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_md()
            .on_click(cx.listener(|app, _, _, cx| {
                app.transcript.update(cx, |view, cx| view.follow(cx));
                app.activity.scroll.set_follow_mode(FollowMode::Tail);
                app.activity.lit = None;
                cx.notify();
            })),
    )
}

impl Adeline {
    pub(super) fn activity_panel(&mut self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let panel = col()
            .id("agent-activity-panel")
            .test_support()
            .role(Role::Group)
            .aria_label("Agent activity panel")
            .relative()
            .size_full()
            .text_color(theme::islands(cx).fg2)
            .children(self.changes_summary(cx));
        let Some(index) = self.selected else {
            return panel.child(
                div()
                    .px(dp(16.))
                    .text_size(dp(theme::T_UI))
                    .text_color(theme::islands(cx).fg3)
                    .child("Start a chat to see agent activity."),
            );
        };
        let thread = &self.workspace().threads[index];
        let entries = timeline(thread);
        let id = thread.id.clone();
        let stats = self.activity_stats(thread, cx);
        let following = self.transcript.read(cx).following();
        self.activity.sync(&id, &entries, following);
        let empty = entries.is_empty();
        let owner = cx.weak_entity();
        let rows = list(self.activity.scroll.clone(), move |ix, _, cx| {
            owner
                .update(cx, |app, cx| {
                    let thread = &app.workspace().threads[index];
                    app.activity_row(thread, ix, &entries[ix], cx)
                })
                .unwrap_or_else(|_| div().into_any_element())
        })
        .size_full()
        .pl(dp(8.))
        .pr(theme::SCROLLBAR_TRACK)
        .pb_2();
        let scroll = self.activity.scroll.clone();
        let width = scroll.viewport_bounds().size.width;
        let estimate = chat::size_probe(move |_, _| {
            if scroll.viewport_bounds().size.width != width {
                scroll.with_uniform_item_height(dp(ROW_HEIGHT));
            }
        });
        let jump = (!following && !empty).then(|| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .pb_2()
                .flex()
                .justify_center()
                .child(jump_to_latest("activity-jump", cx))
        });
        panel
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .when_else(
                        empty,
                        |pane| {
                            pane.child(
                                div()
                                    .px(dp(16.))
                                    .text_size(dp(theme::T_UI))
                                    .text_color(theme::islands(cx).fg3)
                                    .child("No activity yet."),
                            )
                        },
                        |pane| {
                            pane.child(rows)
                                .child(estimate)
                                .child(Scrollbar::vertical(&self.activity.scroll))
                        },
                    )
                    .children(jump),
            )
            .child(div().flex_none().px(dp(16.)).py(dp(14.)).child(stats))
    }

    fn activity_stats(&self, thread: &Thread, cx: &Context<Self>) -> Div {
        let calls: Vec<&Activity> = thread
            .activity
            .iter()
            .filter(|call| call.kind.starts_with("tool:"))
            .collect();
        let failed = calls
            .iter()
            .filter(|call| call.status == conversation::ToolStatus::Failed)
            .count();
        let cells = [
            (
                "Tool calls",
                calls.len().to_string(),
                "Tool calls the agent made",
            ),
            ("Failed calls", failed.to_string(), "Tool calls that failed"),
            (
                "Context",
                thread.context.map_or_else(
                    || "–".to_owned(),
                    |(used, size)| format!("{} of {}", tokens(used), tokens(size)),
                ),
                "Tokens in the agent's context, of its window",
            ),
        ];
        let isl = theme::islands(cx);
        let cell = |(label, value, help): (&'static str, String, &'static str)| {
            let alert = label == "Failed calls" && failed > 0;
            col()
                .id(label)
                .min_w_0()
                .items_center()
                .tooltip(move |window, cx| Tooltip::new(help).build(window, cx))
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_size(dp(theme::T_PROSE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if alert { isl.err } else { isl.fg })
                        .child(value),
                )
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_size(dp(theme::T_CAPTION))
                        .text_color(isl.fg3)
                        .child(label),
                )
        };
        row()
            .justify_between()
            .gap(dp(8.))
            .children(cells.into_iter().map(cell))
    }

    fn activity_row(
        &self,
        thread: &Thread,
        ix: usize,
        entry: &Entry,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let RowParts {
            key,
            glyph,
            label,
            color,
            lit,
            card,
            detail,
        } = match self.entry_parts(thread, entry, cx) {
            Ok(parts) => parts,
            Err(header) => return header,
        };
        let expanded = self.activity.expanded.contains(&key);
        let toggle = key.clone();
        let clicked = entry.clone();
        let hover_key = key.clone();
        let mut button = Button::new(SharedString::from(format!("activity:{key}")))
            .ghost()
            .small()
            .h(dp(ROW_HEIGHT))
            .w_full()
            .selected(expanded)
            .accessibility_label(first_line(&label).to_owned())
            .when(expanded, |button| button.h_auto().py_1())
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .when(expanded, |row| row.items_start())
                    .text_size(dp(theme::T_UI))
                    .text_color(color)
                    .child(
                        div()
                            .w_4()
                            .flex_shrink_0()
                            .flex()
                            .justify_center()
                            .when(expanded, |glyph| glyph.mt_0p5())
                            .child(glyph),
                    )
                    .child(if expanded {
                        div().flex_1().min_w_0().whitespace_normal().child(label)
                    } else {
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(first_line(&label).to_owned())
                    })
                    .child(
                        Icon::default()
                            .path("chevron.svg")
                            .size(rems(0.625))
                            .flex_shrink_0()
                            .when(expanded, |chevron| {
                                chevron.mt_1().rotate(Radians(std::f32::consts::PI))
                            })
                            .text_color(theme.muted_foreground),
                    ),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                toggle_member(&mut app.activity.expanded, toggle.clone());
                let ix = app
                    .activity
                    .entries
                    .iter()
                    .position(|entry| entry.same_row(&clicked))
                    .unwrap_or(ix);
                app.activity.scroll.remeasure_items(ix..ix + 1);
                cx.notify();
            }))
            .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                app.light_message(*hovered, &hover_key, lit, cx);
            }));
        let mono = theme.mono_font_family.clone();
        button
            .interactivity()
            .tooltip(move |window, cx| card_tooltip(card.clone(), mono.clone(), window, cx));
        col()
            .w_full()
            .child(button)
            .when(expanded, |column| {
                column.child(self.activity_detail(&key, detail(), cx))
            })
            .into_any_element()
    }

    fn entry_parts<'a>(
        &self,
        thread: &'a Thread,
        entry: &Entry,
        cx: &Context<Self>,
    ) -> Result<RowParts<'a>, AnyElement> {
        match *entry {
            Entry::Turn { number, message } => Err(self.turn_header(thread, number, message, cx)),
            Entry::Prompt(message) => Ok(self.prompt_parts(thread, message, cx)),
            Entry::Reply { message, ref range } => Ok(self.reply_parts(thread, message, range, cx)),
            Entry::Call(ix) => Ok(self.call_parts(thread, ix, cx)),
        }
    }

    fn turn_header(
        &self,
        thread: &Thread,
        number: usize,
        message: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        row()
            .w_full()
            .pt(dp(if number == 1 { 4. } else { 18. }))
            .pb(dp(4.))
            .px_2()
            .gap_2()
            .text_size(dp(theme::T_CAPTION))
            .text_color(theme.muted_foreground)
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.sidebar_foreground)
                    .child(format!("Turn {number}")),
            )
            .child(div().flex_1())
            .children(message_time(&thread.messages[message].created_at))
            .into_any_element()
    }

    fn prompt_parts<'a>(
        &self,
        thread: &'a Thread,
        message: usize,
        cx: &Context<Self>,
    ) -> RowParts<'a> {
        let text = &thread.messages[message].text;
        let sent = message_time(&thread.messages[message].created_at);
        RowParts {
            key: format!("{}:prompt:{message}", thread.id),
            glyph: icon("user").size(dp(14.)).into_any_element(),
            label: first_line(text).to_owned(),
            color: cx.theme().foreground,
            lit: message,
            card: Card {
                text: excerpt(text, 6, 280),
                meta: sent
                    .clone()
                    .map_or_else(|| "You".into(), |at| format!("You, {at}")),
                preview: None,
            },
            detail: Box::new(move || Detail {
                facts: [
                    sent.map(|at| ("Sent", at)),
                    Some(("Length", format!("≈{} tokens", token_estimate(text)))),
                ]
                .into_iter()
                .flatten()
                .collect(),
                text: Some(excerpt(text, 40, 2000)),
                output: None,
                message: Some((message, false)),
                copy: Some(("Copy", text.clone())),
            }),
        }
    }

    fn reply_parts<'a>(
        &self,
        thread: &'a Thread,
        message: usize,
        range: &Range<usize>,
        cx: &Context<Self>,
    ) -> RowParts<'a> {
        let text = thread.messages[message].text[range.clone()].trim();
        RowParts {
            key: format!("{}:reply:{message}:{}", thread.id, range.start),
            glyph: agent_mark(self.agent_icon(&thread.provider, cx))
                .size(dp(14.))
                .into_any_element(),
            label: first_line(text).to_owned(),
            color: cx.theme().sidebar_foreground,
            lit: message,
            card: Card {
                text: excerpt(text, 6, 280),
                meta: format!(
                    "{}, ≈{} tokens",
                    self.agent_name(&thread.provider),
                    token_estimate(text)
                ),
                preview: None,
            },
            detail: Box::new(move || Detail {
                facts: vec![("Length", format!("≈{} tokens", token_estimate(text)))],
                text: Some(excerpt(text, 40, 2000)),
                output: None,
                message: Some((message, false)),
                copy: Some(("Copy", text.to_owned())),
            }),
        }
    }

    fn call_parts<'a>(&self, thread: &'a Thread, ix: usize, cx: &Context<Self>) -> RowParts<'a> {
        let theme = cx.theme();
        let call = &thread.activity[ix];
        let error = call.kind == "error";
        let failed = error || call.status == conversation::ToolStatus::Failed;
        let closing = call.turn.and_then(|prompt| {
            (prompt + 1..thread.messages.len())
                .take_while(|&i| thread.messages[i].role != MessageRole::User)
                .last()
                .filter(|&i| thread.ends_turn(i))
        });
        let glyph = if call.running {
            chat::spinner()
        } else {
            icon(if error { "flag" } else { tool_icon(call.tool) })
                .size(dp(14.))
                .when(failed, |glyph| glyph.text_color(theme.danger))
                .into_any_element()
        };
        let outcome = outcome(call);
        let status = outcome.clone();
        RowParts {
            key: format!("{}:{ix}", thread.id),
            glyph,
            label: call.name().to_owned(),
            color: if call.running {
                theme.foreground
            } else {
                theme.muted_foreground
            },
            lit: closing.or(call.turn).unwrap_or(0),
            card: Card {
                text: excerpt(call.name(), 4, 280),
                meta: if call.started > 0 && !error {
                    format!("{outcome}, started {}", clock(call.started))
                } else {
                    outcome
                },
                preview: (!call.detail.trim().is_empty()).then(|| excerpt(&call.detail, 3, 240)),
            },
            detail: Box::new(move || {
                let mut facts = vec![("Status", status)];
                if call.started > 0 {
                    facts.push(("Started", clock(call.started)));
                }
                if !call.paths.is_empty() {
                    facts.push(("Files", call.paths.join("\n")));
                }
                Detail {
                    facts,
                    text: error.then(|| call.title.clone()),
                    output: (!call.detail.trim().is_empty())
                        .then(|| excerpt(&call.detail, 14, 1600)),
                    message: closing
                        .map(|closing| (closing, true))
                        .or(call.turn.map(|prompt| (prompt, false))),
                    copy: (!call.detail.trim().is_empty())
                        .then(|| ("Copy output", call.detail.clone())),
                }
            }),
        }
    }

    fn activity_detail(&self, key: &str, detail: Detail, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let fact = |(name, value): (&'static str, String)| {
            row()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .w(rems(3.5))
                        .flex_shrink_0()
                        .text_color(theme.muted_foreground)
                        .child(name),
                )
                .child(div().flex_1().min_w_0().child(value))
        };
        let show = detail.message.map(|(message, steps)| {
            Button::new(SharedString::from(format!("activity-show:{key}")))
                .outline()
                .xsmall()
                .label("Show in chat")
                .on_click(cx.listener(move |app, _, _, cx| app.show_in_chat(message, steps, cx)))
        });
        let copy = detail.copy.map(|(label, text)| {
            Button::new(SharedString::from(format!("activity-copy:{key}")))
                .ghost()
                .xsmall()
                .label(label)
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                })
        });
        col()
            .ml(rems(1.75))
            .mr_1()
            .mt_0p5()
            .mb_2()
            .p_2()
            .gap_1()
            .rounded(theme.radius)
            .bg(theme.background)
            .border_1()
            .border_color(theme.border)
            .text_size(dp(theme::T_CAPTION))
            .when_some(detail.text, |column, text| {
                column.child(
                    div()
                        .pb_1()
                        .text_size(dp(theme::T_UI))
                        .text_color(theme.foreground)
                        .child(text),
                )
            })
            .children(detail.facts.into_iter().map(fact))
            .when_some(detail.output, |column, output| {
                column.child(
                    div()
                        .mt_1()
                        .p_2()
                        .rounded(theme.radius)
                        .bg(theme.muted)
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(output),
                )
            })
            .child(row().mt_1().gap_1().children(show).children(copy))
    }

    fn light_message(&mut self, hovered: bool, row: &str, message: usize, cx: &mut Context<Self>) {
        let lit = if hovered {
            self.activity.hovered = Some(row.to_owned());
            Some(message)
        } else if self.activity.hovered.as_deref() == Some(row) {
            self.activity.hovered = None;
            None
        } else {
            return;
        };
        if lit != self.activity.lit {
            self.activity.lit = lit;
            self.transcript.update(cx, chat::Transcript::invalidate);
        }
    }

    fn show_in_chat(&mut self, message: usize, steps: bool, cx: &mut Context<Self>) {
        if steps && let Some(thread) = self.selected.map(|ix| &self.workspace().threads[ix]) {
            self.runtime
                .expanded_tools
                .insert(format!("summary:{}:{message}", thread.id));
            self.resync_transcript(cx);
        }
        self.activity.lit = Some(message);
        self.transcript
            .update(cx, |view, cx| view.reveal(message, cx));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, duration, excerpt, timeline};
    use adeline_core::conversation::{MessageRole, ToolKind, ToolStatus};
    use adeline_core::data::{Activity, Message, Thread, ToolReport};

    fn message(role: MessageRole, text: &str) -> Message {
        Message {
            role,
            text: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn replies_split_around_the_tool_calls_made_while_writing() {
        let mut thread = Thread {
            messages: vec![message(MessageRole::User, "Fix it")],
            ..Default::default()
        };
        thread.push_message(message(MessageRole::Assistant, "Looking first."));
        let report = |id: &str, title: &str, status, kind| ToolReport {
            id: id.into(),
            title: title.into(),
            status,
            kind,
            ..Default::default()
        };
        thread.apply_tool(
            &report("a", "Read a.rs", ToolStatus::Completed, ToolKind::Read),
            10,
        );
        thread.messages[1].text.push_str(" Found it.");
        thread.apply_tool(
            &report("b", "Edit a.rs", ToolStatus::InProgress, ToolKind::Edit),
            20,
        );
        thread.messages[1].text.push_str(" Done.");
        thread.activity.push(Activity {
            kind: "error".into(),
            title: "Lost".into(),
            ..Default::default()
        });
        let entries = timeline(&thread);
        assert_eq!(
            entries,
            [
                Entry::Turn {
                    number: 1,
                    message: 0
                },
                Entry::Prompt(0),
                Entry::Reply {
                    message: 1,
                    range: 0..14
                },
                Entry::Call(0),
                Entry::Reply {
                    message: 1,
                    range: 14..24
                },
                Entry::Call(1),
                Entry::Reply {
                    message: 1,
                    range: 24..30
                },
                Entry::Call(2),
            ]
        );
        assert_eq!(thread.activity[0].duration_ms(), Some(0));
        assert!(thread.activity[1].running && thread.activity[1].finished == 0);
        assert_eq!(thread.activity[1].name(), "Edit a.rs");
    }

    #[test]
    fn durations_read_at_a_glance() {
        assert_eq!(duration(40), "<0.1s");
        assert_eq!(duration(41_200), "41.2s");
        assert_eq!(duration(59_950), "1m 00s");
        assert_eq!(duration(124_300), "2m 04s");
        assert_eq!(duration(3_900_000), "1h 05m");
    }

    #[test]
    fn excerpts_mark_only_cut_text() {
        assert_eq!(excerpt("a\nb\nc", 2, 99), "a\nb…");
        assert_eq!(excerpt("a\r\nb\r\n", 2, 99), "a\nb");
        assert_eq!(excerpt("a\r\nb\r\nc", 2, 99), "a\nb…");
        assert_eq!(excerpt("abcdef", 2, 3), "abc…");
    }
}
