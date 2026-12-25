use std::collections::VecDeque;
use std::fmt;

use gpui::{App, AsyncApp, Entity};
use language::{Buffer, Location};
use project::{
    CodeAction, Project, ProjectPath,
    lsp_store::{OpenLspBufferHandle, SymbolLocation},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use text::ToPoint as _;
use text::{Anchor, Bias, Point, PointUtf16, Unclipped};

/// Identifies a specific symbol (declaration or usage) in the source code.
///
/// Use the file path, line number, and symbol name from file outlines, grep results, or other tool outputs to populate these fields.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct SymbolLocator {
    /// The relative path of the file containing the symbol (e.g. "crates/editor/src/editor.rs").
    pub file_path: String,

    /// The 1-based line number where the symbol appears. Use the line numbers from file outlines or grep results.
    pub line: u32,

    /// The name of the symbol (function name, type name, variable name, etc.)
    pub symbol_name: String,
}

pub struct PendingCodeActions {
    pub actions: Vec<CodeAction>,
    pub buffer: Entity<Buffer>,
}

pub type CodeActionStore = Entity<Option<PendingCodeActions>>;

pub struct ResolvedSymbol {
    pub symbol_name: String,
    pub buffer: Entity<Buffer>,
    pub position: Anchor,
    /// Keeps the buffer registered with its language servers for the lifetime
    /// of the LSP request. Dropping this early makes the buffer ineligible for
    /// `Project::references`, `Project::definitions`, and related requests.
    pub _lsp_handle: OpenLspBufferHandle,
}

fn register_buffer_with_language_servers(
    project: &Entity<Project>,
    buffer: &Entity<Buffer>,
    cx: &mut AsyncApp,
) -> OpenLspBufferHandle {
    project.update(cx, |project, cx| {
        project.register_buffer_with_language_servers(buffer, cx)
    })
}

pub struct SymbolCandidate {
    pub name: String,
    pub kind: String,
    pub display_path: String,
    pub line: u32,
    pub container_name: Option<String>,
    pub external: bool,
    project_path: Option<ProjectPath>,
    range: std::ops::Range<Unclipped<PointUtf16>>,
}

pub enum SymbolResolution {
    Resolved(ResolvedSymbol),
    Candidates(String),
}

impl SymbolCandidate {
    async fn resolve(
        &self,
        project: &Entity<Project>,
        cx: &mut AsyncApp,
    ) -> Result<ResolvedSymbol, String> {
        let Some(project_path) = self.project_path.clone() else {
            return Err(format!(
                "Symbol '{}' is outside the project ({})",
                self.name, self.display_path
            ));
        };
        let buffer = project
            .update(cx, |project, cx| project.open_buffer(project_path, cx))
            .await
            .map_err(|error| format!("Failed to open '{}': {error}", self.display_path))?;
        let lsp_handle = register_buffer_with_language_servers(project, &buffer, cx);

        let is_current = buffer.read_with(cx, |buffer, _cx| {
            let snapshot = buffer.snapshot();
            let row = self.range.start.0.row;
            if row > snapshot.max_point().row {
                return false;
            }
            let line_start = Point::new(row, 0);
            let line_end = Point::new(row, snapshot.line_len(row));
            snapshot
                .text_for_range(line_start..line_end)
                .collect::<String>()
                .contains(&self.name)
        });
        if !is_current {
            return Err(format!(
                "Symbol '{}' is no longer at {}:{}",
                self.name, self.display_path, self.line
            ));
        }

        let position = buffer.read_with(cx, |buffer, _cx| {
            let point = buffer.clip_point_utf16(self.range.start, Bias::Left);
            buffer.anchor_before(point)
        });
        Ok(ResolvedSymbol {
            symbol_name: self.name.clone(),
            buffer,
            position,
            _lsp_handle: lsp_handle,
        })
    }
}

pub async fn resolve_symbol_candidates(
    project: &Entity<Project>,
    query: &str,
    file_path_scope: Option<&str>,
    cx: &mut AsyncApp,
) -> Result<Vec<SymbolCandidate>, String> {
    let symbols = project
        .update(cx, |project, cx| project.symbols(query, cx))
        .await
        .map_err(|error| format!("Symbol search failed: {error}"))?;

    let mut candidates = Vec::new();
    for symbol in symbols {
        let (project_path, display_path, external) = match symbol.path {
            SymbolLocation::InProject(project_path) => {
                let display_path = project_path.path.to_string();
                if let Some(scope) = file_path_scope
                    && !display_path.ends_with(scope)
                {
                    continue;
                }
                (Some(project_path), display_path, false)
            }
            SymbolLocation::OutsideProject { abs_path, .. } => {
                (None, abs_path.display().to_string(), true)
            }
        };
        candidates.push(SymbolCandidate {
            name: symbol.name,
            kind: format!("{:?}", symbol.kind),
            display_path,
            line: symbol.range.start.0.row + 1,
            container_name: symbol.container_name,
            external,
            project_path,
            range: symbol.range,
        });
    }

    candidates.sort_by(|a, b| {
        (&a.name, &a.display_path, a.line, &a.kind).cmp(&(
            &b.name,
            &b.display_path,
            b.line,
            &b.kind,
        ))
    });
    candidates.dedup_by(|a, b| {
        a.name == b.name && a.display_path == b.display_path && a.line == b.line && a.kind == b.kind
    });
    candidates.truncate(10);
    Ok(candidates)
}

pub async fn resolve_symbol_input(
    project: &Entity<Project>,
    symbol: Option<SymbolLocator>,
    symbol_name: Option<String>,
    file_path: Option<String>,
    cx: &mut AsyncApp,
) -> Result<SymbolResolution, String> {
    if let Some(symbol) = symbol {
        let resolved = symbol.resolve(project, cx).await?;
        return Ok(SymbolResolution::Resolved(resolved));
    }

    let Some(symbol_name) = symbol_name else {
        return Err("Provide `symbol` or `symbol_name`.".to_string());
    };
    let candidates =
        resolve_symbol_candidates(project, &symbol_name, file_path.as_deref(), cx).await?;

    if candidates.is_empty() {
        return Ok(SymbolResolution::Candidates(format!(
            "No symbols found for '{symbol_name}'."
        )));
    }
    if candidates.len() > 1 {
        let mut message = format!("Multiple symbols match '{symbol_name}':\n");
        for candidate in &candidates {
            let container = candidate
                .container_name
                .as_deref()
                .map(|container| format!(" ({container})"))
                .unwrap_or_default();
            let external = if candidate.external {
                " [outside project]"
            } else {
                ""
            };
            message.push_str(&format!(
                "- {}:{}{external} — {}{} [{}]\n",
                candidate.display_path, candidate.line, candidate.name, container, candidate.kind
            ));
        }
        message.push_str("Specify file_path and line to choose one.");
        return Ok(SymbolResolution::Candidates(message));
    }

    let candidate = candidates.into_iter().next().expect("one candidate");
    match candidate.resolve(project, cx).await {
        Ok(resolved) => Ok(SymbolResolution::Resolved(resolved)),
        Err(error) => Ok(SymbolResolution::Candidates(format!(
            "{error}. Re-run symbol search."
        ))),
    }
}

pub const MAX_LINE_DISPLAY_LEN: usize = 200;

pub struct LocationDisplay {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub snippet: String,
    pub truncated: bool,
}

impl LocationDisplay {
    pub fn from_location(location: &Location, cx: &App) -> Self {
        let snapshot = location.buffer.read(cx).snapshot();
        let range =
            location.range.start.to_point(&snapshot)..location.range.end.to_point(&snapshot);
        let path = location
            .buffer
            .read(cx)
            .file()
            .map(|f| f.full_path(cx).display().to_string())
            .unwrap_or_else(|| "<untitled>".to_string());

        let start_line = range.start.row + 1;
        let end_line = range.end.row + 1;

        let line_len = snapshot.line_len(range.start.row);
        let truncated = line_len as usize > MAX_LINE_DISPLAY_LEN;
        let snippet: String = snapshot
            .text_for_range(Point::new(range.start.row, 0)..Point::new(range.start.row, line_len))
            .flat_map(|chunk| chunk.chars())
            .skip_while(|c| c.is_whitespace())
            .take(MAX_LINE_DISPLAY_LEN)
            .collect::<String>();
        let snippet = snippet.trim_end().to_string();

        Self {
            path,
            start_line,
            end_line,
            snippet,
            truncated,
        }
    }
}

impl fmt::Display for LocationDisplay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let truncated_label = if self.truncated { " (truncated)" } else { "" };
        if self.start_line == self.end_line {
            writeln!(f, "{}#L{}{truncated_label}", self.path, self.start_line)?;
        } else {
            writeln!(
                f,
                "{}#L{}-{}{truncated_label}",
                self.path, self.start_line, self.end_line
            )?;
        }
        writeln!(f, "```")?;
        writeln!(f, "{}", self.snippet)?;
        write!(f, "```")
    }
}

/// Searches for `needle` in a char iterator, returning the byte offset of the
/// first occurrence without collecting the full iterator into a string.
///
/// Equivalent to [`str::find`]
fn find_in_char_iter(chars: impl Iterator<Item = char>, needle: &str) -> Option<usize> {
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.is_empty() {
        return Some(0);
    }

    let mut window: VecDeque<char> = VecDeque::with_capacity(needle_chars.len());
    let mut byte_offsets: VecDeque<usize> = VecDeque::with_capacity(needle_chars.len());
    let mut byte_offset = 0usize;

    for ch in chars {
        window.push_back(ch);
        byte_offsets.push_back(byte_offset);
        byte_offset += ch.len_utf8();

        if window.len() > needle_chars.len() {
            window.pop_front();
            byte_offsets.pop_front();
        }

        if window.len() == needle_chars.len()
            && window.iter().zip(needle_chars.iter()).all(|(a, b)| a == b)
        {
            return byte_offsets.front().copied();
        }
    }

    None
}

impl SymbolLocator {
    /// Resolves this locator into a concrete buffer and position.
    ///
    /// Opens the file at `file_path`, then searches for `symbol_name` on the
    /// specified `line`. Returns an error if the file can't be found, the line
    /// is out of range, or the symbol name doesn't appear on that line.
    /// If the symbol name appears multiple times on the line, uses the first
    /// occurrence.
    pub async fn resolve(
        &self,
        project: &Entity<Project>,
        cx: &mut AsyncApp,
    ) -> Result<ResolvedSymbol, String> {
        let Self {
            file_path,
            line,
            symbol_name,
        } = self;

        let open_buffer_task = project.update(cx, |project, cx| {
            let Some(project_path) = project.find_project_path(file_path, cx) else {
                return Err(format!("Could not find path '{file_path}' in project",));
            };
            Ok(project.open_buffer(project_path, cx))
        })?;

        let buffer = open_buffer_task
            .await
            .map_err(|e| format!("Failed to open '{}': {e}", self.file_path))?;
        let lsp_handle = register_buffer_with_language_servers(project, &buffer, cx);

        let position = buffer.read_with(cx, |buffer, _cx| {
            let snapshot = buffer.snapshot();
            let row = line.saturating_sub(1);

            if row > snapshot.max_point().row {
                let line_count = snapshot.max_point().row + 1;
                return Err(format!(
                    "Line {line} is beyond the end of '{file_path}' (file has {line_count} lines)",
                ));
            }

            let line_len = snapshot.line_len(row);
            let line_start = Point::new(row, 0);
            let line_end = Point::new(row, line_len);
            let line_chars = || {
                snapshot
                    .text_for_range(line_start..line_end)
                    .flat_map(|chunk| chunk.chars())
            };

            let byte_offset = find_in_char_iter(line_chars(), symbol_name).ok_or_else(|| {
                let preview: String = line_chars()
                    .skip_while(|c| c.is_whitespace())
                    .take(MAX_LINE_DISPLAY_LEN)
                    .collect();
                format!(
                    "Symbol '{symbol_name}' not found on line {line} of '{file_path}'. \
                     Line content: '{}'",
                    preview.trim_end()
                )
            })?;

            Ok(snapshot.anchor_before(Point::new(row, byte_offset as u32)))
        })?;

        Ok(ResolvedSymbol {
            symbol_name: self.symbol_name.clone(),
            buffer,
            position,
            _lsp_handle: lsp_handle,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::proptest::prelude::*;

    #[gpui::property_test]
    fn find_in_char_iter_test(
        // limited character sets to increase odds of finding matches
        #[strategy = "[abcd]{100,1000}"] haystack: String,
        #[strategy = "[abcd]{1,5}"] needle: String,
    ) -> Result<(), TestCaseError> {
        let expected = haystack.find(&needle);
        let actual = find_in_char_iter(haystack.chars(), &needle);
        prop_assert_eq!(actual, expected);
        Ok::<_, TestCaseError>(())
    }
}
