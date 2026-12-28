//! Mermaid kanban markdown export and import for kanban boards.
//!
//! Renders a [`Board`] and its tasks as a mermaid kanban markdown block using
//! the `section`-based syntax, and parses that markdown back into a
//! [`ParsedBoard`] suitable for re-creating the board through the service layer.
//!
//! ## Format
//!
//! ````text
//! ```mermaid
//! kanban
//! %% kanban board: <optional board name>
//! %% kanban column status: backlog
//! %% kanban column wip: 5
//!   section Backlog
//!     Task Title 1
//!     Task Title 2
//! %% kanban column status: in_progress
//!   section In Progress
//!     Task Title 3
//! ```
//! ````
//!
//! The format is intentionally minimal: columns (sections), task titles,
//! and column WIP limits (the optional `%% kanban column wip: N` line —
//! without it the pre-change format silently dropped the one flow-control
//! mechanism a board carries). Rich metadata (description, criteria,
//! labels, assignees) is not preserved — the round-trip is structural,
//! not semantic. Task titles with special characters (quotes, brackets,
//! unicode, backslashes) are escaped on export and unescaped on parse so
//! they survive the round-trip unchanged.
//!
//! ## Why not the official mermaid kanban syntax?
//!
//! The official syntax (`columnId[Title]` / `taskId[Description]`) requires
//! unique identifiers and square-bracket-quoted descriptions. The `section`
//! syntax is simpler, human-editable, and round-trips task titles verbatim
//! without identifier management. It renders correctly in any mermaid renderer
//! that supports the `kanban` directive.

use crate::kanban::{Board, ColumnDef, Task, TaskStatus};

/// Errors returned by [`parse_mermaid_kanban`].
#[derive(Debug, thiserror::Error)]
pub enum MermaidParseError {
    /// The markdown did not contain a `kanban` directive on its own line.
    #[error("not a mermaid kanban block: missing `kanban` directive")]
    MissingKanbanDirective,
    #[error("kanban has {count} columns but at most {max} distinct task statuses are supported")]
    TooManyColumns { count: usize, max: usize },
    #[error("kanban columns map more than once to status {status}")]
    DuplicateStatus { status: TaskStatus },
    #[error("kanban section {column:?} has no preceding `%% kanban column status:` comment")]
    MissingColumnStatus { column: String },
    #[error("invalid kanban column status {status:?}")]
    InvalidColumnStatus { status: String },
    #[error("invalid kanban column WIP limit {wip:?}: expected a non-negative integer")]
    InvalidColumnWip { wip: String },
    #[error(
        "invalid kanban board done_requires_verification {value:?}: expected 'true' or 'false'"
    )]
    InvalidDoneGate { value: String },
}

/// A parsed column from mermaid kanban markdown: a name and the task titles
/// in the order they appeared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedColumn {
    pub name: String,
    pub status: TaskStatus,
    /// The column's WIP limit when the markdown carried a
    /// `%% kanban column wip: N` line before the section; absent → no
    /// limit.
    pub wip_limit: Option<u32>,
    pub tasks: Vec<String>,
}

/// A parsed board from mermaid kanban markdown: an optional board name (from
/// the `%% kanban board: <name>` comment), the structural Done-gate policy
/// (from the `%% kanban board done_requires_verification: <bool>` comment),
/// and the columns in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedBoard {
    pub name: Option<String>,
    /// The board's structural Done-gate policy as declared by the document.
    /// `None` when the header is absent — the caller's own policy (request
    /// override or reserved-name convention) decides.
    pub done_requires_verification: Option<bool>,
    pub columns: Vec<ParsedColumn>,
}

/// Escape a task title for mermaid kanban markdown. The title appears on its
/// own indented line under a `section`, so the only characters that need
/// escaping are those that would break line parsing: newlines (which would
/// start a new line and be misread as a task or section) and leading
/// whitespace (which would change indentation). We also escape backslash
/// so the unescape step is unambiguous.
fn escape_title(title: &str) -> String {
    title
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .trim()
        .to_string()
}

/// Escape a column name for its `section` line. Newlines would otherwise
/// start a new line that the parser reads as a directive or task.
fn escape_column_name(name: &str) -> String {
    name.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

/// Unescape a task title parsed from mermaid kanban markdown. Reverses
/// [`escape_title`].
fn unescape_title(title: &str) -> String {
    let mut result = String::with_capacity(title.len());
    let mut chars = title.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('\\') => result.push('\\'),
                Some('n') => result.push('\n'),
                Some('r') => result.push('\r'),
                Some(other) => {
                    result.push('\\');
                    result.push(other);
                }
                None => result.push('\\'),
            }
        } else {
            result.push(c);
        }
    }
    result
}

/// Render a board and its tasks as mermaid kanban markdown.
///
/// Tasks are grouped by their column's status, preserving the board's column
/// order. Within each column, tasks are reversed from the input order so that
/// the markdown lists them in creation order (oldest first). This matches the
/// convention that `task_list` returns newest-first, and the parsed markdown's
/// source order is creation order (see the round-trip tests).
pub fn export_board_to_mermaid(board: &Board, tasks: &[Task]) -> String {
    let mut out = String::from("```mermaid\nkanban\n");
    out.push_str(&format!(
        "%% kanban board: {}\n",
        escape_column_name(&board.name)
    ));
    if board.done_requires_verification {
        out.push_str("%% kanban board done_requires_verification: true\n");
    }
    for column in &board.columns {
        out.push_str(&format!(
            "%% kanban column status: {}\n",
            column.status.as_str()
        ));
        if let Some(wip) = column.wip_limit {
            out.push_str(&format!("%% kanban column wip: {wip}\n"));
        }
        out.push_str(&format!("  section {}\n", escape_column_name(&column.name)));
        let mut column_tasks = tasks
            .iter()
            .filter(|task| task.status == column.status)
            .collect::<Vec<_>>();
        column_tasks.reverse();
        for task in column_tasks {
            out.push_str(&format!("    {}\n", escape_title(&task.title)));
        }
    }
    out.push_str("```");
    out
}

/// Parse mermaid kanban markdown into a [`ParsedBoard`].
///
/// Returns [`MermaidParseError::MissingKanbanDirective`] if the markdown does
/// not contain the `kanban` directive on its own line. The error message
/// references `kanban` so callers can distinguish "not a kanban block" from
/// other parse failures.
pub fn parse_mermaid_kanban(markdown: &str) -> Result<ParsedBoard, MermaidParseError> {
    // Strip the ```mermaid ... ``` fence if present. We tolerate markdown
    // with or without the fence, and with or without leading/trailing
    // whitespace, but we require the `kanban` directive.
    let body = strip_code_fence(markdown);

    let mut name: Option<String> = None;
    let mut done_requires_verification: Option<bool> = None;
    let mut columns: Vec<ParsedColumn> = Vec::new();
    let mut current_column: Option<usize> = None;
    let mut pending_status: Option<TaskStatus> = None;
    let mut pending_wip: Option<u32> = None;

    let mut saw_kanban_directive = false;

    for raw_line in body.lines() {
        let line = raw_line.trim_end();
        if line.is_empty() {
            continue;
        }
        let trimmed = line.trim_start();
        let leading_ws = line.len() - trimmed.len();

        // Task lines are recognized by indentation before any directive
        // check. Export writes tasks at four spaces and directives/sections
        // at zero/two, so a title that equals `kanban`, starts with `%%`, or
        // starts with `section ` is still a task — the previous order parsed
        // it as a directive and lost or rejected the title (F039).
        if let Some(idx) = current_column
            && leading_ws >= 4
        {
            let title = unescape_title(trimmed);
            columns[idx].tasks.push(title);
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("%%") {
            let rest = rest.trim();
            if let Some(board_name) = rest.strip_prefix("kanban board:") {
                // Board directives are header-only: a line after the first
                // section is column/task content, not a board declaration.
                if columns.is_empty() {
                    let board_name = board_name.trim();
                    if !board_name.is_empty() {
                        name = Some(unescape_title(board_name));
                    }
                }
            } else if let Some(raw) = rest.strip_prefix("kanban board done_requires_verification:")
            {
                if columns.is_empty() {
                    let raw = raw.trim();
                    done_requires_verification = Some(match raw {
                        "true" => true,
                        "false" => false,
                        other => {
                            return Err(MermaidParseError::InvalidDoneGate {
                                value: other.to_string(),
                            });
                        }
                    });
                }
            } else if let Some(status) = rest.strip_prefix("kanban column status:") {
                let status = status.trim();
                pending_status = Some(TaskStatus::parse_str(status).ok_or_else(|| {
                    MermaidParseError::InvalidColumnStatus {
                        status: status.to_string(),
                    }
                })?);
            } else if let Some(wip) = rest.strip_prefix("kanban column wip:") {
                // The most recent wip line before a section applies; a
                // non-integer is refused visibly, not silently dropped.
                let wip = wip.trim();
                let parsed =
                    wip.parse::<u32>()
                        .map_err(|_| MermaidParseError::InvalidColumnWip {
                            wip: wip.to_string(),
                        })?;
                pending_wip = Some(parsed);
            }
            continue;
        }

        // `kanban` directive — must appear on its own line (after trimming).
        if trimmed == "kanban" {
            saw_kanban_directive = true;
            continue;
        }

        // If we haven't seen the `kanban` directive yet, we can't parse
        // sections. Keep scanning — the directive might appear later in an
        // oddly-ordered file. In practice it's always first.
        if !saw_kanban_directive {
            continue;
        }

        // `section <name>` — starts the column described by the preceding
        // explicit status comment. Implicit name/order inference is not supported.
        if let Some(column_name) = trimmed.strip_prefix("section ") {
            let column_name = unescape_title(column_name.trim());
            let status =
                pending_status
                    .take()
                    .ok_or_else(|| MermaidParseError::MissingColumnStatus {
                        column: column_name.clone(),
                    })?;
            columns.push(ParsedColumn {
                name: column_name,
                status,
                wip_limit: pending_wip.take(),
                tasks: Vec::new(),
            });
            current_column = Some(columns.len() - 1);
            continue;
        }

        // Any other non-empty line under a section is ignored: task lines
        // were already claimed by the indentation check above.
    }

    if !saw_kanban_directive {
        return Err(MermaidParseError::MissingKanbanDirective);
    }

    Ok(ParsedBoard {
        name,
        done_requires_verification,
        columns,
    })
}

/// Strip a ```mermaid ... ``` code fence from `markdown`, returning the inner
/// body. If no fence is present, returns `markdown` unchanged.
fn strip_code_fence(markdown: &str) -> String {
    let trimmed = markdown.trim();
    if let Some(after_open) = trimmed.strip_prefix("```mermaid") {
        // Remove the opening fence line and any trailing ``` fence.
        let after_open = after_open.trim_start_matches('\n');
        if let Some(before_close) = after_open.strip_suffix("```") {
            before_close.trim_end_matches('\n').to_string()
        } else {
            // Opening fence but no closing — take everything after the opening.
            after_open.to_string()
        }
    } else if let Some(after_open) = trimmed.strip_prefix("```") {
        // Generic ``` fence (not ```mermaid). Tolerate it.
        let after_open = after_open.trim_start_matches('\n');
        if let Some(before_close) = after_open.strip_suffix("```") {
            before_close.trim_end_matches('\n').to_string()
        } else {
            after_open.to_string()
        }
    } else {
        markdown.to_string()
    }
}

/// Build [`ColumnDef`]s from explicit parsed statuses.
///
/// Every section carries its current-format status metadata. More than five
/// columns or duplicate statuses are rejected; no name or position inference
/// remains.
pub fn columns_from_parsed(parsed: &ParsedBoard) -> Result<Vec<ColumnDef>, MermaidParseError> {
    if parsed.columns.len() > TaskStatus::STANDARD_ORDER.len() {
        return Err(MermaidParseError::TooManyColumns {
            count: parsed.columns.len(),
            max: TaskStatus::STANDARD_ORDER.len(),
        });
    }

    let mut used = std::collections::HashSet::new();
    parsed
        .columns
        .iter()
        .enumerate()
        .map(|(position, column)| {
            if !used.insert(column.status) {
                return Err(MermaidParseError::DuplicateStatus {
                    status: column.status,
                });
            }
            let mut definition =
                ColumnDef::new(column.name.clone(), column.status, position as u32);
            if let Some(wip) = column.wip_limit {
                definition = definition.with_wip_limit(wip);
            }
            Ok(definition)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        MermaidParseError, TaskStatus, columns_from_parsed, export_board_to_mermaid,
        parse_mermaid_kanban,
    };
    use crate::kanban::{Board, KanbanService, Task, TaskSpec};
    use hkask_types::WebID;

    /// The structural Done-gate policy round-trips through the mermaid
    /// header, and a non-boolean value is refused visibly.
    #[test]
    fn done_gate_header_round_trips_and_rejects_non_boolean() {
        let mut board = Board::new(
            "Gated Board".to_string(),
            WebID::new(),
            KanbanService::standard_columns(),
        );
        board.done_requires_verification = true;
        let markdown = export_board_to_mermaid(&board, &[]);
        assert!(
            markdown.contains("%% kanban board done_requires_verification: true"),
            "export must carry the policy header: {markdown}"
        );
        let parsed = parse_mermaid_kanban(&markdown).expect("exported board parses");
        assert_eq!(parsed.done_requires_verification, Some(true));

        let refused =
            parse_mermaid_kanban("kanban\n%% kanban board done_requires_verification: yes\n");
        assert!(
            matches!(refused, Err(MermaidParseError::InvalidDoneGate { .. })),
            "a non-boolean policy must be refused, got {refused:?}"
        );
    }

    /// expect: "Current Mermaid import requires explicit status metadata for every section."
    /// [P3] Motivating: Generative Space — import never guesses workflow identity.
    /// [P4] Constraining: Clear Boundaries — implicit legacy sections are rejected.
    /// pre: a section has no `kanban column status` comment
    /// post: parsing returns MissingColumnStatus
    #[test]
    fn implicit_column_status_is_rejected() {
        let error = parse_mermaid_kanban("kanban\n  section Backlog\n")
            .expect_err("implicit status must be rejected");
        assert!(matches!(
            error,
            super::MermaidParseError::MissingColumnStatus { .. }
        ));
    }

    /// expect: "Explicit status metadata preserves custom column names without inference."
    /// [P3] Motivating: Generative Space — displayed names and workflow states vary independently.
    /// [P4] Constraining: Clear Boundaries — each section names exactly one status.
    /// pre: Queue explicitly names Ready and Inbox explicitly names Backlog
    /// post: parsed columns retain those exact statuses and source order
    #[test]
    fn explicit_column_status_is_preserved() {
        let markdown = "kanban\n%% kanban column status: ready\n  section Queue\n%% kanban column status: backlog\n  section Inbox\n";
        let parsed = parse_mermaid_kanban(markdown).expect("explicit format parses");
        let columns = columns_from_parsed(&parsed).expect("columns map uniquely");
        assert_eq!(columns.len(), 2);
        assert_eq!(columns[0].status, TaskStatus::Ready);
        assert_eq!(columns[1].status, TaskStatus::Backlog);
    }

    /// expect: "Mermaid import rejects workflows that cannot map one-to-one onto TaskStatus."
    /// [P3] Motivating: Generative Space — imported columns remain unambiguous workflow states.
    /// [P4] Constraining: Clear Boundaries — no sixth column silently aliases Backlog.
    /// pre: a mermaid board contains six sections but TaskStatus has five variants
    /// post: column conversion returns an explicit error
    #[test]
    fn six_columns_are_rejected_instead_of_falling_back_to_backlog() {
        let markdown = "kanban\n%% kanban column status: backlog\n  section One\n%% kanban column status: ready\n  section Two\n%% kanban column status: in_progress\n  section Three\n%% kanban column status: review\n  section Four\n%% kanban column status: done\n  section Five\n%% kanban column status: backlog\n  section Six\n";
        let parsed = parse_mermaid_kanban(markdown).expect("valid mermaid parses");
        assert!(columns_from_parsed(&parsed).is_err());
    }

    /// expect: "Column WIP limits survive the export/import round-trip."
    /// pre: a column's markdown carries a `%% kanban column wip: N` line
    /// post: the parsed column keeps the limit; a column without the line
    /// keeps none
    #[test]
    fn column_wip_limits_round_trip() {
        let markdown = "kanban\n%% kanban board: WIP Board\n%% kanban column status: ready\n%% kanban column wip: 2\n  section Ready\n%% kanban column status: done\n  section Done\n";
        let parsed = parse_mermaid_kanban(markdown).expect("wip format parses");
        assert_eq!(parsed.columns[0].wip_limit, Some(2));
        assert_eq!(parsed.columns[1].wip_limit, None, "no wip line, no limit");
        let columns = columns_from_parsed(&parsed).expect("columns map");
        assert_eq!(columns[0].wip_limit, Some(2));
        assert_eq!(columns[1].wip_limit, None);
    }

    /// expect: "Titles that collide with directive syntax survive export/import."
    /// pre: tasks are titled `kanban`, `%% note`, and `section work`
    /// post: the exported markdown parses and every title is recovered
    #[test]
    fn directive_like_task_titles_round_trip() {
        let owner = WebID::new();
        let board = Board::new(
            "Directive Titles".to_string(),
            owner,
            KanbanService::standard_columns(),
        );
        let titles = ["kanban", "%% note", "section work"];
        let tasks: Vec<Task> = titles
            .iter()
            .map(|title| Task::new(board.id, TaskSpec::new((*title).to_string()), owner))
            .collect();

        let markdown = export_board_to_mermaid(&board, &tasks);
        let parsed = parse_mermaid_kanban(&markdown)
            .expect("directive-like titles must not break the parse");
        let mut recovered: Vec<String> = parsed
            .columns
            .iter()
            .flat_map(|column| column.tasks.clone())
            .collect();
        recovered.sort();
        let mut expected = titles.to_vec();
        expected.sort();
        assert_eq!(recovered, expected, "markdown was:\n{markdown}");
    }

    /// expect: "A malformed WIP limit is refused visibly, not silently dropped."
    /// pre: a wip comment carries a non-integer
    /// post: parsing returns InvalidColumnWip naming the value
    #[test]
    fn column_name_newlines_cannot_inject_board_directives() {
        let mut board = Board::new(
            "Injection Probe".to_string(),
            WebID::new(),
            KanbanService::standard_columns(),
        );
        let injected = "Backlog\n%% kanban board done_requires_verification: false";
        board.columns[0].name = injected.to_string();

        let markdown = export_board_to_mermaid(&board, &[]);
        let parsed = parse_mermaid_kanban(&markdown).expect("escaped column name parses");
        assert_eq!(
            parsed.done_requires_verification, None,
            "a column name must not inject a board directive: {markdown}"
        );
        assert_eq!(
            parsed.columns[0].name, injected,
            "the escaped column name round-trips verbatim"
        );
    }

    #[test]
    fn board_directives_after_the_header_are_ignored() {
        let markdown = "kanban\n\
                           %% kanban board done_requires_verification: true\n\
                           %% kanban column status: backlog\n\
                           \x20\x20section Backlog\n\
                           %% kanban board done_requires_verification: false\n";
        let parsed = parse_mermaid_kanban(markdown).expect("header directive parses");
        assert_eq!(
            parsed.done_requires_verification,
            Some(true),
            "a post-header board directive must not override the header"
        );
    }

    #[test]
    fn malformed_column_wip_is_refused() {
        let error = parse_mermaid_kanban(
            "kanban\n%% kanban column status: backlog\n%% kanban column wip: many\n  section Backlog\n",
        )
        .expect_err("a non-integer wip must be rejected");
        assert!(
            matches!(error, super::MermaidParseError::InvalidColumnWip { ref wip } if wip == "many"),
            "the refusal names the malformed value: {error}"
        );
    }
}
