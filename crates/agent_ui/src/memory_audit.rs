//! Opt-in native conversation lifecycle workload with a GPUI submission witness.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use crate::{
    AgentPanel, AgentThreadSource, ConversationView,
    conversation_view::subagent_sessions_referenced_by_tool_calls,
};
use agent_client_protocol::v2::schema::SessionId;
use anyhow::{Context as _, Result};
use gpui::{
    App, AsyncWindowContext, Entity, Global, WindowId,
    profiler::{FrameEvent, FrameTimingCollector},
};
use settings::Settings as _;

mod scripted_model;
pub use scripted_model::{ExpectedRequest, ScriptedModel, ScriptedReply, ScriptedStep};

#[derive(Clone)]
struct Target {
    window: WindowId,
    session: SessionId,
    text: String,
    paint_at: Rc<Cell<Option<Instant>>>,
}

impl Global for Target {}

struct TranscriptSubmission {
    target: Target,
    frames: FrameTimingCollector,
    matched_draw: Option<Instant>,
}

impl TranscriptSubmission {
    /// Arm before dispatching the action. `text` must be a complete Markdown block.
    fn arm(cx: &mut App, window: WindowId, session: SessionId, text: String) -> Self {
        let frames = FrameTimingCollector::new();
        let target = Target {
            window,
            session,
            text,
            paint_at: Rc::default(),
        };
        cx.set_global(target.clone());
        Self {
            target,
            frames,
            matched_draw: None,
        }
    }

    /// Platform submission time, not a compositor/display acknowledgment.
    fn poll(&mut self) -> Option<Instant> {
        let paint_at = self.target.paint_at.get()?;
        match_submission(
            self.target.window,
            paint_at,
            &mut self.matched_draw,
            self.frames.collect_unseen(),
        )
    }

    fn disarm(&self, cx: &mut App) {
        if cx
            .try_global::<Target>()
            .is_some_and(|target| Rc::ptr_eq(&target.paint_at, &self.target.paint_at))
        {
            cx.remove_global::<Target>();
        }
    }
}

/// Submit via the native conversation's ordinary message editor and send path.
pub fn send_parent_prompt(
    view: &Entity<ConversationView>,
    prompt: &str,
    window: &mut gpui::Window,
    cx: &mut App,
) -> Result<()> {
    let root = view
        .read(cx)
        .root_thread_view()
        .context("audit parent view not loaded")?;
    let thread = root.read(cx).thread.read(cx);
    anyhow::ensure!(
        thread.is_idle_for_retention(),
        "audit parent is not idle before send"
    );
    let editor = root.read(cx).message_editor.clone();
    let editor_text: String = editor.read(cx).text(cx).chars().take(200).collect();
    anyhow::ensure!(
        editor.read(cx).is_empty(cx) && !prompt.is_empty(),
        "audit requires an empty editor and nonempty prompt; editor text={editor_text:?}"
    );
    editor.update(cx, |editor, cx| editor.insert_text(prompt, window, cx));
    let inserted = editor.read(cx).text(cx);
    anyhow::ensure!(
        inserted == prompt,
        "audit editor text changed during insert: expected {prompt:?}, got {inserted:?}"
    );
    root.update(cx, |thread, cx| thread.send(window, cx));
    Ok(())
}

pub(crate) struct SpawnTurn {
    pub parent_prompt: &'static str,
    pub parent_reply: &'static str,
    pub child_prompt: &'static str,
    pub child_reply: &'static str,
    call_id: &'static str,
}

pub(crate) const SEED_TURNS: [SpawnTurn; 2] = [
    SpawnTurn {
        parent_prompt: "Audit parent first prompt",
        parent_reply: "Audit parent first reply",
        child_prompt: "Audit first child prompt",
        child_reply: "Audit first child reply",
        call_id: "audit-spawn-first",
    },
    SpawnTurn {
        parent_prompt: "Audit parent second prompt",
        parent_reply: "Audit parent second reply",
        child_prompt: "Audit second child prompt",
        child_reply: "Audit second child reply",
        call_id: "audit-spawn-second",
    },
];

pub(crate) const FOLLOW_UP: SpawnTurn = SpawnTurn {
    parent_prompt: "Audit parent follow-up prompt",
    parent_reply: "Audit parent follow-up reply",
    child_prompt: "Audit child follow-up prompt",
    child_reply: "Audit child follow-up reply",
    call_id: "audit-spawn-resume",
};

const STAGE_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(5);

impl SpawnTurn {
    pub(crate) fn script(&self, resume: Option<SessionId>) -> [ScriptedStep; 3] {
        [
            ScriptedStep {
                request: ExpectedRequest::UserMarker(self.parent_prompt.into()),
                reply: ScriptedReply::Spawn {
                    call_id: self.call_id.into(),
                    label: self.child_prompt.into(),
                    prompt: self.child_prompt.into(),
                    resume,
                },
            },
            ScriptedStep {
                request: ExpectedRequest::UserMarker(self.child_prompt.into()),
                reply: ScriptedReply::Text(self.child_reply.into()),
            },
            ScriptedStep {
                request: ExpectedRequest::SpawnResult(self.call_id.into()),
                reply: ScriptedReply::Text(self.parent_reply.into()),
            },
        ]
    }
}

pub(crate) fn verify_seeded_parent(
    view: &ConversationView,
    parent: &SessionId,
    cx: &App,
) -> Result<[SessionId; 2]> {
    let root = view
        .root_thread(cx)
        .context("audit parent view not loaded")?;
    let thread = root.read(cx);
    anyhow::ensure!(
        thread.session_id() == parent && thread.is_idle_for_retention(),
        "audit parent changed or was not idle after seeding"
    );
    let mut children = subagent_sessions_referenced_by_tool_calls(thread);
    let first = children.next().context("missing first audit child")?;
    let second = children.next().context("missing second audit child")?;
    anyhow::ensure!(
        children.next().is_none() && first != second && first != parent && second != parent,
        "expected exactly two distinct child IDs on the audit parent"
    );
    let expected = SEED_TURNS
        .iter()
        .flat_map(|turn| [turn.parent_prompt, turn.parent_reply])
        .collect::<Vec<_>>();
    let transcript = thread.to_markdown(cx);
    anyhow::ensure!(
        transcript
            .lines()
            .filter(|line| expected.contains(line))
            .eq(expected.iter().copied()),
        "audit parent messages missing, duplicated or out of order"
    );
    Ok([first.clone(), second.clone()])
}

/// Seed an idle, empty native conversation through its message editor.
/// Returns IDs only: callers must not keep an owning view handle across close.
async fn seed_parent(
    panel: &Entity<AgentPanel>,
    model: &ScriptedModel,
    cx: &mut AsyncWindowContext,
) -> Result<(SessionId, [SessionId; 2])> {
    let parent = cx.update(|_, cx| -> Result<_> {
        let root = panel
            .read(cx)
            .active_agent_thread(cx)
            .context("missing audit parent")?;
        let thread = root.read(cx);
        anyhow::ensure!(thread.entries().is_empty(), "audit parent must start empty");
        Ok(thread.session_id().clone())
    })??;
    for turn in &SEED_TURNS {
        send_scripted_turn(panel, model, turn, None, cx)?;
        await_parent_turn(panel, model, &parent, turn, cx).await?;
    }
    let children = cx.update(|_, cx| {
        let view = panel
            .read(cx)
            .active_conversation_view()
            .context("missing seeded audit conversation")?;
        verify_seeded_parent(view.read(cx), &parent, cx)
    })??;
    Ok((parent, children))
}

fn send_scripted_turn(
    panel: &Entity<AgentPanel>,
    model: &ScriptedModel,
    turn: &SpawnTurn,
    resume: Option<SessionId>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    model.enqueue(turn.script(resume))?;
    panel.update_in(cx, |panel, window, cx| -> Result<()> {
        let view = panel
            .active_conversation_view()
            .context("missing audit conversation")?;
        let native = view
            .read(cx)
            .as_native_thread(cx)
            .context("audit requires a native parent")?;
        anyhow::ensure!(
            native
                .read(cx)
                .model()
                .is_some_and(|selected| model.matches_model(selected)),
            "audit refuses to send through a non-scripted model"
        );
        send_parent_prompt(view, turn.parent_prompt, window, cx)
    })?
}

async fn await_parent_turn(
    panel: &Entity<AgentPanel>,
    model: &ScriptedModel,
    parent: &SessionId,
    turn: &SpawnTurn,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let started = Instant::now();
    loop {
        if model.is_drained()?
            && cx.update(|_, cx| {
                panel.read(cx).active_agent_thread(cx).is_some_and(|root| {
                    let thread = root.read(cx);
                    thread.session_id() == parent
                        && thread.is_idle_for_retention()
                        && thread
                            .to_markdown(cx)
                            .lines()
                            .any(|line| line == turn.parent_reply)
                })
            })?
        {
            return Ok(());
        }
        anyhow::ensure!(
            started.elapsed() < STAGE_TIMEOUT,
            "audit parent did not finish {}",
            turn.call_id
        );
        cx.background_executor().timer(POLL_INTERVAL).await;
    }
}

pub struct CycleReceipt {
    pub parent: SessionId,
    pub children: [SessionId; 2],
    pub reopen: Duration,
    pub navigation: Duration,
}

/// Open a fresh native draft through the panel and wait for its model to be
/// selectable. The caller must have installed the script in an isolated profile.
pub async fn prepare_draft(
    panel: &Entity<AgentPanel>,
    model: &ScriptedModel,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    use language_model::LanguageModelProvider as _;
    panel.update_in(cx, |panel, window, cx| {
        panel.activate_new_thread(true, AgentThreadSource::AgentPanel, window, cx);
    })?;
    let started = Instant::now();
    loop {
        let ready = cx.update(|_, cx| {
            let Some(view) = panel.read(cx).visible_conversation_view() else {
                return false;
            };
            let Some(native) = view.read(cx).as_native_thread(cx) else {
                return false;
            };
            let Some(selected) = model.default_model(cx) else {
                return false;
            };
            native.update(cx, |thread, cx| thread.set_model(selected, cx));
            true
        })?;
        if ready {
            return Ok(());
        }
        anyhow::ensure!(
            started.elapsed() < STAGE_TIMEOUT,
            "native audit draft did not load"
        );
        cx.background_executor().timer(POLL_INTERVAL).await;
    }
}

/// Drive one cycle on a visible panel in an isolated editor, starting from its
/// empty native draft. The caller owns process-level sampling and startup.
pub async fn run_cycle(
    panel: &Entity<AgentPanel>,
    model: &ScriptedModel,
    cx: &mut AsyncWindowContext,
) -> Result<CycleReceipt> {
    cx.update(|_, cx| -> Result<()> {
        anyhow::ensure!(
            agent_settings::AgentSettings::get_global(cx).max_idle_retained_threads == 0,
            "audit requires idle retention limit zero"
        );
        let view = panel
            .read(cx)
            .visible_conversation_view()
            .context("audit panel has no visible conversation")?
            .read(cx);
        let native = view
            .as_native_thread(cx)
            .context("audit requires a native draft")?;
        anyhow::ensure!(
            native
                .read(cx)
                .model()
                .is_some_and(|selected| model.matches_model(selected)),
            "audit refuses to send through a non-scripted model"
        );
        Ok(())
    })??;
    let (parent, children) = seed_parent(panel, model, cx).await?;
    let reopen =
        close_reopen_parent(panel, &parent, &children, SEED_TURNS[1].parent_reply, cx).await?;
    let first = &children[0];
    let started = Instant::now();
    loop {
        let loaded = cx.update(|_, cx| -> Result<bool> {
            let view = panel
                .read(cx)
                .visible_conversation_view()
                .context("audit panel has no visible conversation")?
                .read(cx);
            for (id, turn) in children.iter().zip(&SEED_TURNS) {
                let Some(child) = view.thread_view(id) else {
                    return Ok(false);
                };
                let thread = child.read(cx).thread.read(cx);
                if !thread.is_idle_for_retention() {
                    return Ok(false);
                }
                verify_child(thread, id, turn, None, cx)?;
            }
            Ok(true)
        })??;
        if loaded {
            break;
        }
        anyhow::ensure!(
            started.elapsed() < STAGE_TIMEOUT,
            "audit children did not replay after reopen"
        );
        cx.background_executor().timer(POLL_INTERVAL).await;
    }

    let (started, mut frame) = panel.update_in(cx, |panel, window, cx| -> Result<_> {
        let view = panel
            .visible_conversation_view()
            .context("audit parent is not visible")?
            .clone();
        let frame = TranscriptSubmission::arm(
            cx,
            window.window_handle().window_id(),
            first.clone(),
            SEED_TURNS[0].child_reply.into(),
        );
        let started = Instant::now();
        view.update(cx, |view, cx| {
            view.navigate_to_thread(first.clone(), window, cx)
        });
        Ok((started, frame))
    })??;
    let navigation = await_submission(&mut frame, started, "child navigation", cx).await?;
    cx.update(|_, cx| {
        let thread =
            visible_thread(panel.read(cx), cx).context("navigated child is not visible")?;
        verify_child(thread, first, &SEED_TURNS[0], None, cx)
    })??;
    let mut frame = cx.update(|window, cx| {
        TranscriptSubmission::arm(
            cx,
            window.window_handle().window_id(),
            first.clone(),
            FOLLOW_UP.child_reply.into(),
        )
    })?;
    let started = Instant::now();
    let followed_up = async {
        send_scripted_turn(panel, model, &FOLLOW_UP, Some(first.clone()), cx)?;
        await_parent_turn(panel, model, &parent, &FOLLOW_UP, cx).await?;
        await_submission(&mut frame, started, "resumed child", cx).await?;
        cx.update(|_, cx| -> Result<()> {
            let panel = panel.read(cx);
            let child = visible_thread(panel, cx).context("resumed child is not visible")?;
            verify_child(child, first, &SEED_TURNS[0], Some(&FOLLOW_UP), cx)?;
            let root = panel
                .active_agent_thread(cx)
                .context("resumed child lost its parent")?;
            anyhow::ensure!(
                subagent_sessions_referenced_by_tool_calls(root.read(cx)).eq([
                    first,
                    &children[1],
                    first
                ]),
                "follow-up tool call did not reference the original child exactly once"
            );
            Ok(())
        })?
    }
    .await;
    cx.update(|_, cx| frame.disarm(cx))?;
    followed_up?;
    close_parent(panel, &parent, &children, cx).await?;
    verify_persisted_child(first, &SEED_TURNS[0], Some(&FOLLOW_UP), cx).await?;
    verify_persisted_child(&children[1], &SEED_TURNS[1], None, cx).await?;
    Ok(CycleReceipt {
        parent,
        children,
        reopen,
        navigation,
    })
}

fn verify_child(
    thread: &acp_thread::AcpThread,
    id: &SessionId,
    seed: &SpawnTurn,
    follow_up: Option<&SpawnTurn>,
    cx: &App,
) -> Result<()> {
    let expected = std::iter::once(seed)
        .chain(follow_up)
        .fold(String::new(), |mut out, turn| {
            use std::fmt::Write as _;
            write!(
                out,
                "## User\n\n{}\n\n## Assistant\n\n{}\n\n",
                turn.child_prompt, turn.child_reply
            )
            .expect("writing to String");
            out
        });
    anyhow::ensure!(
        thread.session_id() == id && thread.to_markdown(cx) == expected,
        "audit child {id} identity or transcript mismatch"
    );
    Ok(())
}

async fn verify_persisted_child(
    id: &SessionId,
    seed: &SpawnTurn,
    follow_up: Option<&SpawnTurn>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    use futures::future::{Either, select};
    let load = cx.update(|_, cx| {
        let store = agent::ThreadStore::try_global(cx).context("missing audit thread store")?;
        Ok::<_, anyhow::Error>(store.update(cx, |store, cx| store.load_thread(id.clone(), cx)))
    })??;
    let timer = cx.background_executor().timer(STAGE_TIMEOUT);
    let Either::Left((loaded, _)) = select(load, timer).await else {
        anyhow::bail!("timed out reading audit child {id} from storage");
    };
    let saved = loaded?.with_context(|| format!("missing persisted audit child {id}"))?;
    let expected = std::iter::once(seed).chain(follow_up).flat_map(|turn| {
        [
            (language_model::Role::User, turn.child_prompt),
            (language_model::Role::Assistant, turn.child_reply),
        ]
    });
    let messages = saved
        .messages
        .iter()
        .flat_map(|message| message.to_request());
    anyhow::ensure!(
        messages
            .map(|message| match message.content.as_slice() {
                [language_model::MessageContent::Text(text)] => Some((message.role, text.clone())),
                _ => None,
            })
            .eq(expected.map(|(role, text)| Some((role, text.to_owned())))),
        "persisted audit child {id} transcript mismatch"
    );
    Ok(())
}

/// Run close–reopen for an idle native conversation without deleting its metadata.
async fn close_reopen_parent(
    panel: &Entity<AgentPanel>,
    parent: &SessionId,
    children: &[SessionId; 2],
    parent_marker: &str,
    cx: &mut AsyncWindowContext,
) -> Result<Duration> {
    let expected = cx.update(|_, cx| -> Result<_> {
        let root = panel
            .read(cx)
            .active_agent_thread(cx)
            .context("missing audit parent view")?;
        let thread = root.read(cx);
        anyhow::ensure!(
            thread.session_id() == parent && thread.is_idle_for_retention(),
            "active audit parent must be idle"
        );
        let expected = thread.to_markdown(cx);
        anyhow::ensure!(
            expected
                .lines()
                .filter(|line| *line == parent_marker)
                .count()
                == 1,
            "expected exactly one parent marker before release"
        );
        Ok(expected)
    })??;
    close_parent(panel, parent, children, cx).await?;

    let (started, mut frame) = panel.update_in(cx, |panel, window, cx| {
        let window_id = window.window_handle().window_id();
        let frame = TranscriptSubmission::arm(cx, window_id, parent.clone(), parent_marker.into());
        let started = Instant::now();
        panel.open_thread(parent.clone(), None, None, window, cx);
        (started, frame)
    })?;
    let elapsed = await_submission(&mut frame, started, "restored parent", cx).await?;
    cx.update(|_, cx| -> Result<()> {
        let thread =
            visible_thread(panel.read(cx), cx).context("submitted audit parent is missing")?;
        anyhow::ensure!(thread.session_id() == parent, "wrong parent after reopen");
        anyhow::ensure!(
            thread.to_markdown(cx) == expected,
            "parent transcript changed on replay"
        );
        Ok(())
    })??;
    Ok(elapsed)
}

async fn close_parent(
    panel: &Entity<AgentPanel>,
    parent: &SessionId,
    children: &[SessionId; 2],
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let release = panel.update_in(cx, |panel, window, cx| -> Result<_> {
        let root = panel
            .active_agent_thread(cx)
            .context("missing audit parent before close")?;
        let thread = root.read(cx);
        anyhow::ensure!(
            thread.session_id() == parent && thread.is_idle_for_retention(),
            "wrong or busy audit parent before close"
        );
        let connection = thread
            .connection()
            .clone()
            .downcast::<agent::NativeAgentConnection>()
            .context("audit requires a native agent connection")?;
        let [first, second] = children;
        let release = agent::SessionReleaseProbe::arm(
            &connection,
            [parent.clone(), first.clone(), second.clone()],
            cx,
        )?;
        drop(root);
        panel.activate_draft(false, AgentThreadSource::AgentPanel, window, cx);
        Ok(release)
    })??;

    let deadline = Instant::now() + STAGE_TIMEOUT;
    while !cx.update(|_, cx| release.drained(cx))?? {
        anyhow::ensure!(Instant::now() < deadline, "audit release did not drain");
        cx.background_executor().timer(POLL_INTERVAL).await;
    }

    Ok(())
}

fn visible_thread<'a>(panel: &'a AgentPanel, cx: &'a App) -> Option<&'a acp_thread::AcpThread> {
    let view = panel.visible_conversation_view()?.read(cx);
    Some(view.active_thread()?.read(cx).thread.read(cx))
}

async fn await_submission(
    frame: &mut TranscriptSubmission,
    started: Instant,
    stage: &str,
    cx: &mut AsyncWindowContext,
) -> Result<Duration> {
    let result = async {
        loop {
            if let Some(submitted) = frame.poll() {
                return submitted
                    .checked_duration_since(started)
                    .context("frame submitted before audit action");
            }
            anyhow::ensure!(
                started.elapsed() < STAGE_TIMEOUT,
                "{stage} did not submit its marker"
            );
            cx.background_executor().timer(POLL_INTERVAL).await;
        }
    }
    .await;
    cx.update(|_, cx| frame.disarm(cx))?;
    result
}

fn match_submission(
    window: WindowId,
    paint_at: Instant,
    matched_draw: &mut Option<Instant>,
    events: impl IntoIterator<Item = FrameEvent>,
) -> Option<Instant> {
    for event in events {
        match event {
            FrameEvent::Draw(draw) if draw.window_id == window => {
                *matched_draw = (draw.draw_start <= paint_at && paint_at <= draw.draw_end)
                    .then_some(draw.draw_end);
            }
            FrameEvent::Present(present) if present.window_id == window => {
                if matched_draw.take().is_some_and(|draw_end| {
                    draw_end <= present.present_start
                        && present.present_start <= present.present_end
                }) {
                    return Some(present.present_end);
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn paint_marker(
    cx: &App,
    window: WindowId,
    session: &SessionId,
    text: &str,
) -> Option<impl gpui::IntoElement + use<>> {
    use gpui::Styled as _;

    let target = cx.try_global::<Target>()?;
    if target.window != window
        || &target.session != session
        || target.text != text
        || target.paint_at.get().is_some()
    {
        return None;
    }
    let paint_at = target.paint_at.clone();
    Some(
        gpui::canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                if bounds.intersects(&window.content_mask().bounds) && paint_at.get().is_none() {
                    paint_at.set(Some(Instant::now()));
                }
            },
        )
        .absolute()
        .inset_0(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::profiler::{FrameTiming, PresentTiming};

    #[test]
    fn submission_requires_marked_draw_followed_by_present_for_the_same_window() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let window = WindowId::from(1);
        let other = WindowId::from(2);
        let draw = |window_id, from, to| {
            FrameEvent::Draw(FrameTiming {
                window_id,
                draw_start: at(from),
                draw_end: at(to),
                invalidations: 1,
                dirty_at: None,
                refresh_interval: None,
                signal_at: None,
                phases: Default::default(),
            })
        };
        let present = |window_id| {
            FrameEvent::Present(PresentTiming {
                window_id,
                present_start: at(8),
                present_end: at(9),
                animation_interval: None,
            })
        };
        let mut state = None;
        assert_eq!(
            match_submission(window, at(3), &mut state, [present(window)]),
            None
        );
        assert_eq!(
            match_submission(
                window,
                at(3),
                &mut state,
                [draw(other, 2, 4), present(window)]
            ),
            None
        );
        assert_eq!(
            match_submission(
                window,
                at(3),
                &mut state,
                [draw(window, 2, 4), draw(window, 5, 6), present(window)]
            ),
            None
        );
        assert_eq!(
            match_submission(
                window,
                at(3),
                &mut state,
                [draw(window, 2, 4), present(other)]
            ),
            None
        );
        assert_eq!(
            match_submission(window, at(3), &mut state, [present(window)]),
            Some(at(9))
        );
        assert_eq!(
            match_submission(window, at(3), &mut state, [present(window)]),
            None
        );
    }
}
