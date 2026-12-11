use crate::tools::tool_observation::{
    ReadObservation, ReadOutcome, ReadPathKind, ReadResponseKind, digest_hex,
};
use crate::{AgentTool, ReadFileTool, ReadFileToolInput, ToolCallEventStream, ToolInput};
use action_log::ActionLog;
use fs::Fs as _;
use gpui::{AppContext as _, TestAppContext};
use language_model::LanguageModelToolResultContent;
use project::{FakeFs, Project};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use util::path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ReadTaskStratum {
    TargetedSmall,
    LargeFile,
    MultiFileLocalization,
    RepeatedAroundEdit,
    OutlineTruncationFallback,
}

impl ReadTaskStratum {
    const ALL: [Self; 5] = [
        Self::TargetedSmall,
        Self::LargeFile,
        Self::MultiFileLocalization,
        Self::RepeatedAroundEdit,
        Self::OutlineTruncationFallback,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ReadTaskSplit {
    Development,
    HeldOut,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ReadTaskStep {
    Read {
        path: String,
        start_line: Option<u32>,
        end_line: Option<u32>,
        expected_text: String,
    },
    Overwrite {
        path: String,
        content: String,
    },
}

#[derive(Clone, Debug, Serialize)]
struct ReadFileTask {
    id: String,
    stratum: ReadTaskStratum,
    split: ReadTaskSplit,
    prompt: String,
    steps: Vec<ReadTaskStep>,
    required_evidence: Vec<String>,
    expected_outcome: &'static str,
}

impl ReadFileTask {
    fn digest(&self) -> String {
        let bytes = serde_json::to_vec(self).expect("read task serializes");
        digest_hex(&bytes)
    }
}

#[derive(Clone, Debug)]
struct ReadFixture {
    id: usize,
    small_path: String,
    small_content: String,
    edited_small_content: String,
    large_path: String,
    large_content: String,
    second_path: String,
    second_content: String,
    plain_path: String,
    plain_content: String,
    long_line_path: String,
    long_line_content: String,
}

impl ReadFixture {
    fn new(id: usize) -> Self {
        let directory = format!("root/fixture_{id}");
        let small_content = format!("pub fn small_{id}() -> usize {{\n    {id}\n}}\n");
        let edited_small_content =
            format!("pub fn small_{id}_v2() -> usize {{\n    {}\n}}\n", id + 1);
        let large_content = (0..900)
            .map(|n| format!("pub fn large_symbol_{id}_{n}() -> usize {{\n    {n}\n}}\n"))
            .collect::<String>();
        let second_content = format!("pub fn second_{id}() -> usize {{\n    {}\n}}\n", id + 1);
        let plain_content = format!("START{id}\n{}", "plain line\n".repeat(2_000));
        let long_line_content = format!("START{id}{}\n", "x".repeat(3_000));
        Self {
            id,
            small_path: format!("{directory}/small.rs"),
            small_content,
            edited_small_content,
            large_path: format!("{directory}/large.rs"),
            large_content,
            second_path: format!("{directory}/second.rs"),
            second_content,
            plain_path: format!("{directory}/plain.zzz"),
            plain_content,
            long_line_path: format!("{directory}/long_line.txt"),
            long_line_content,
        }
    }

    fn split(&self) -> ReadTaskSplit {
        if self.id < 6 {
            ReadTaskSplit::Development
        } else {
            ReadTaskSplit::HeldOut
        }
    }

    fn tasks(&self) -> Vec<ReadFileTask> {
        let id = self.id;
        let split = self.split();
        let read_step =
            |path: &str, start_line, end_line, expected_text: String| ReadTaskStep::Read {
                path: path.to_string(),
                start_line,
                end_line,
                expected_text,
            };
        vec![
            ReadFileTask {
                id: format!("targeted_small_{id:02}"),
                stratum: ReadTaskStratum::TargetedSmall,
                split,
                prompt: "Read the small fixture and report its function.".into(),
                steps: vec![read_step(
                    &self.small_path,
                    None,
                    None,
                    format!("pub fn small_{id}()"),
                )],
                required_evidence: vec![format!("pub fn small_{id}()")],
                expected_outcome: "small_file_full_content",
            },
            ReadFileTask {
                id: format!("large_file_{id:02}"),
                stratum: ReadTaskStratum::LargeFile,
                split,
                prompt: "Localize the first generated function, then read its implementation."
                    .into(),
                steps: vec![
                    read_step(&self.large_path, None, None, format!("large_symbol_{id}_0")),
                    read_step(
                        &self.large_path,
                        Some(1),
                        Some(6),
                        format!("pub fn large_symbol_{id}_0()"),
                    ),
                ],
                required_evidence: vec![format!("pub fn large_symbol_{id}_0()")],
                expected_outcome: "outline_then_targeted_range",
            },
            ReadFileTask {
                id: format!("multi_file_localization_{id:02}"),
                stratum: ReadTaskStratum::MultiFileLocalization,
                split,
                prompt: "Read both fixture files and report their functions.".into(),
                steps: vec![
                    read_step(&self.small_path, None, None, format!("pub fn small_{id}()")),
                    read_step(
                        &self.second_path,
                        None,
                        None,
                        format!("pub fn second_{id}()"),
                    ),
                ],
                required_evidence: vec![
                    format!("pub fn small_{id}()"),
                    format!("pub fn second_{id}()"),
                ],
                expected_outcome: "both_files_evidence",
            },
            ReadFileTask {
                id: format!("repeated_around_edit_{id:02}"),
                stratum: ReadTaskStratum::RepeatedAroundEdit,
                split,
                prompt: "Read the fixture before and after an external edit.".into(),
                steps: vec![
                    read_step(&self.small_path, None, None, format!("pub fn small_{id}()")),
                    ReadTaskStep::Overwrite {
                        path: self.small_path.clone(),
                        content: self.edited_small_content.clone(),
                    },
                    read_step(
                        &self.small_path,
                        None,
                        None,
                        format!("pub fn small_{id}_v2()"),
                    ),
                ],
                required_evidence: vec![
                    format!("pub fn small_{id}()"),
                    format!("pub fn small_{id}_v2()"),
                ],
                expected_outcome: "fresh_content_replaces_stale",
            },
            ReadFileTask {
                id: format!("outline_truncation_fallback_{id:02}"),
                stratum: ReadTaskStratum::OutlineTruncationFallback,
                split,
                prompt: "Exercise the no-outline fallback and long-line truncation.".into(),
                steps: vec![
                    read_step(&self.plain_path, None, None, "First 1KB".to_string()),
                    read_step(
                        &self.long_line_path,
                        None,
                        None,
                        "line truncated to 2000 chars".to_string(),
                    ),
                ],
                required_evidence: vec![
                    "First 1KB".to_string(),
                    "line truncated to 2000 chars".to_string(),
                ],
                expected_outcome: "fallback_and_truncation_visible",
            },
        ]
    }
}

fn all_tasks() -> Vec<ReadFileTask> {
    (0..10)
        .flat_map(|id| ReadFixture::new(id).tasks())
        .collect()
}

fn content_text(content: LanguageModelToolResultContent) -> String {
    match content {
        LanguageModelToolResultContent::Text(text) => text.to_string(),
        other => panic!("expected text read result, got {other:?}"),
    }
}

async fn run_task_steps(
    task: &ReadFileTask,
    fs: &FakeFs,
    tool: &Arc<ReadFileTool>,
    cx: &mut TestAppContext,
) -> (String, Vec<ReadObservation>) {
    let sink = crate::tools::tool_observation::ReadObservationSink::default();
    let mut output = String::new();
    for step in &task.steps {
        match step {
            ReadTaskStep::Read {
                path,
                start_line,
                end_line,
                expected_text,
            } => {
                let (event_stream, _) = ToolCallEventStream::test();
                let event_stream = event_stream.with_read_observation_sink(sink.clone());
                let input = ReadFileToolInput {
                    path: path.clone(),
                    start_line: *start_line,
                    end_line: *end_line,
                    start_byte: None,
                    end_byte: None,
                };
                let result = cx
                    .update(|cx| {
                        tool.clone()
                            .run(ToolInput::resolved(input), event_stream, cx)
                    })
                    .await;
                let text = content_text(result.unwrap_or_else(|error| {
                    panic!("{}: read failed: {}", task.id, content_text(error))
                }));
                assert!(
                    text.contains(expected_text),
                    "{}: expected {expected_text:?} in read output",
                    task.id
                );
                output.push_str(&text);
            }
            ReadTaskStep::Overwrite { path, content } => {
                let absolute = PathBuf::from("/").join(path);
                fs.write(&absolute, content.as_bytes()).await.unwrap();
                cx.run_until_parked();
            }
        }
    }
    (output, sink.snapshot())
}

#[gpui::test]
async fn read_file_task_corpus_is_complete_and_executable(cx: &mut TestAppContext) {
    crate::tests::init_test(cx);
    let tasks = all_tasks();
    assert_eq!(tasks.len(), 50);
    for stratum in ReadTaskStratum::ALL {
        assert_eq!(
            tasks.iter().filter(|task| task.stratum == stratum).count(),
            10,
            "{stratum:?}"
        );
    }
    assert_eq!(
        tasks
            .iter()
            .filter(|task| task.split == ReadTaskSplit::Development)
            .count(),
        30
    );
    assert_eq!(
        tasks
            .iter()
            .filter(|task| task.split == ReadTaskSplit::HeldOut)
            .count(),
        20
    );
    let digests = tasks.iter().map(ReadFileTask::digest).collect::<Vec<_>>();
    assert_eq!(
        digests
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        50,
        "task digests must be unique"
    );
    assert_eq!(
        digests,
        all_tasks()
            .iter()
            .map(ReadFileTask::digest)
            .collect::<Vec<_>>()
    );

    for fixture_id in 0..10 {
        let fixture = ReadFixture::new(fixture_id);
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(path!("/root"), serde_json::json!({})).await;
        let directory = PathBuf::from("/").join(format!("root/fixture_{fixture_id}"));
        fs.create_dir(&directory).await.unwrap();
        for (name, content) in [
            ("small.rs", &fixture.small_content),
            ("large.rs", &fixture.large_content),
            ("second.rs", &fixture.second_content),
            ("plain.zzz", &fixture.plain_content),
            ("long_line.txt", &fixture.long_line_content),
        ] {
            fs.write(&directory.join(name), content.as_bytes())
                .await
                .unwrap();
        }
        let project = Project::test(fs.clone(), [path!("/root").as_ref()], cx).await;
        let language_registry = project.read_with(cx, |project, _| project.languages().clone());
        language_registry.add(language::rust_lang());
        let action_log = cx.new(|_| ActionLog::new(project.clone()));
        let tool = Arc::new(ReadFileTool::new(project.clone(), action_log, true));

        for task in fixture.tasks() {
            let (output, observations) = run_task_steps(&task, &fs, &tool, cx).await;
            for evidence in &task.required_evidence {
                assert!(
                    output.contains(evidence),
                    "{}: missing required evidence {evidence:?}",
                    task.id
                );
            }
            assert!(
                observations
                    .iter()
                    .all(|observation| observation.outcome == ReadOutcome::Success),
                "{}: every read should succeed",
                task.id
            );
            assert!(
                observations.iter().all(|observation| {
                    observation.path_kind == ReadPathKind::Project
                        && observation.context_epoch == 0
                        && observation.content_sha256.is_some()
                        && observation.source_path.is_some()
                        && observation.file_mtime.is_some()
                }),
                "{}: observations must carry project/path/mtime/digest metadata",
                task.id
            );
            match task.stratum {
                ReadTaskStratum::LargeFile => {
                    assert_eq!(observations[0].response_kind, ReadResponseKind::Outline);
                    assert_eq!(observations[1].response_kind, ReadResponseKind::Range);
                }
                ReadTaskStratum::RepeatedAroundEdit => {
                    assert_eq!(observations.len(), 2);
                    assert_ne!(
                        observations[0].content_sha256, observations[1].content_sha256,
                        "{}: external edit must change the content digest",
                        task.id
                    );
                }
                ReadTaskStratum::OutlineTruncationFallback => {
                    assert_eq!(
                        observations[0].response_kind,
                        ReadResponseKind::OutlineFallback
                    );
                    assert!(observations[1].truncated_lines > 0);
                }
                _ => {}
            }
        }
    }
}
