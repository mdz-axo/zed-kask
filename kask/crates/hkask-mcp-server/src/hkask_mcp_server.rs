#![cfg_attr(not(test), forbid(unsafe_code))]
#![warn(clippy::let_underscore_future)]
//! hKask MCP Server — MCP server utilities and startup verification.
//!
//! Provides the lightweight layer that all hKask MCP servers depend on:
//! - Server scaffolding (McpToolError, ServerContext, CredentialRequirement, run_stdio_server)
//! - URL validation, identifier validation, and path containment
//! - Macros for tool-surface pins, ontology annotation, and server construction

pub mod loopback;
pub mod loopback_announcement;
pub(crate) mod security;
pub mod server;

#[cfg(feature = "http-guard")]
pub use security::http_guard;

#[cfg(feature = "nostr-transport")]
pub mod nostr_transport;

// NOTE: The canonical MCP server registry lives in
// `kask_bridge::mcp_servers::BUILT_IN_MCP_SERVERS` (id + binary + description).
// Do NOT re-introduce a parallel list here — it drifts (the previous
// `BUILTIN_SERVERS` used id `"kanban"` while the canonical list uses
// `"kata-kanban"`, and the two contradicted each other silently).

// `hkask_types::tool_schema` is the canonical home of these items; this
// re-export is the documented single import site for MCP servers (see
// docs/diataxis/hkask-mcp-server/reference.md — "re-exported from
// `hkask_types::tool_schema` at the crate root" so server crates need no
// direct hkask-types dependency for the tool-schema contract). Do not
// remove without updating those docs and the pin test.
pub use hkask_types::{
    AnyJsonValue, find_boolean_schema_positions, optional_string_enum, optional_string_enum_list,
    string_enum,
};
#[cfg(feature = "memory")]
pub use server::map_memory_store_error;
pub use server::{
    CredentialRequirement, McpError, ServerContext, ToolContext, current_call_provenance,
    db_passphrase_requirement, db_passphrase_requirement_optional_with,
    db_passphrase_requirement_with, execute_tool, parse_env_warn, parse_env_warn_trimmed,
    resolve_server_db_path, run_stdio_server, validate_identifier, validate_path,
    validate_tool_url_with_dns, with_call_provenance,
};
pub use server::{
    MAX_READ_BYTES, contain_for_read, contain_for_write, ensure_existing_dir, ensure_existing_file,
    map_infra_error, map_io_error, map_join_error, read_capped, write_contained,
};
#[cfg(feature = "storage")]
pub use server::{ServerDatabase, map_database_error, open_server_db};
#[cfg(feature = "keystore")]
pub use server::{resolve_credential, resolve_db_passphrase};

/// Run an MCP server with stdio transport.
///
/// This is the canonical entry point for all hKask MCP servers.
/// Each server's `main.rs` should call this directly.
#[must_use = "result must be used"]
pub async fn run_server<S, F>(
    name: &str,
    version: &str,
    factory: F,
    credentials: Vec<CredentialRequirement>,
) -> Result<(), McpError>
where
    S: rmcp::ServiceExt<rmcp::RoleServer>,
    S: rmcp::Service<rmcp::RoleServer>,
    F: FnOnce(ServerContext) -> Result<S, McpError>,
{
    run_stdio_server(name, version, factory, credentials).await
}

/// Pin a server's registered tool surface with one macro call: exact count,
/// build.rs-generated `TOOL_NAMES` parity, nullable-vs-required consistency,
/// and bare-boolean schema absence against the live router — so silent
/// registration or schema drift fails a test instead of degrading at dispatch.
/// Every built-in server invokes this macro once in its test module.
///
/// The invoking test module must bring `TOOL_NAMES` into scope: either a
/// crate-root `include!(concat!(env!("OUT_DIR"), "/tool_names.gen.rs"))`
/// re-exported through the module's `use super::*`, or a module-local
/// include directly inside the test module. Unqualified `TOOL_NAMES` below
/// resolves at the call site either way.
///
/// `$test_name` keeps each server's historical count-test name (docs cite
/// them); the name test is fixed-shape everywhere.
///
/// # Example
/// ```ignore
/// #[cfg(test)]
/// mod tool_surface_tests {
///     use super::*;
///     include!(concat!(env!("OUT_DIR"), "/tool_names.gen.rs"));
///     hkask_mcp_server::tool_surface_pin!(
///         TrainingServer::combined_router(),
///         "combined_router",
///         9,
///         tool_surface_is_exactly_9_registered_tools,
///     );
/// }
/// ```
#[macro_export]
macro_rules! tool_surface_pin {
    ($router:expr, $router_name:literal, $expected:literal, $test_name:ident $(,)?) => {
        $crate::tool_surface_pin!(
            $router,
            $router_name,
            $expected,
            $test_name,
            except: [],
        );
    };
    ($router:expr, $router_name:literal, $expected:literal, $test_name:ident, except: [$($except:literal),* $(,)?] $(,)?) => {
        #[test]
        fn $test_name() {
            let n = $router.list_all().len();
            assert_eq!(
                n, $expected,
                "{} registered tool surface changed; got {}",
                $router_name, n
            );
        }

        #[test]
        fn tool_names_match_live_router() {
            let mut live: Vec<String> = $router
                .list_all()
                .iter()
                .map(|tool| tool.name.to_string())
                .collect();
            live.sort();
            let mut generated: Vec<&str> = TOOL_NAMES.to_vec();
            generated.sort();
            assert_eq!(
                generated,
                live.iter().map(String::as_str).collect::<Vec<_>>(),
                concat!(
                    "TOOL_NAMES (build.rs-generated) must match the live ",
                    $router_name,
                    " surface"
                )
            );
        }

        /// 3fac9cfa (b), the shared half of the CU-32 fix: a property that
        /// accepts null is optional, so the live schema must not list it
        /// under `required`. `schemars` cannot see through a `schema_with`
        /// enumeration that the field is an `Option`: without
        /// `#[serde(default)]` it lists the field as required. The server
        /// accepts the call without the field, so the schema misstates the
        /// contract — a caller following it sends an explicit null on every
        /// call. No provider this editor talks to needs the stricter shape
        /// (the one tool path that carries `strict` sets it false).
        #[test]
        fn no_nullable_property_is_listed_as_required() {
            let accepts_null = |property: &serde_json::Value| {
                let names_null = |node: &serde_json::Value| match &node["type"] {
                    serde_json::Value::String(kind) => kind == "null",
                    serde_json::Value::Array(kinds) => kinds.iter().any(|kind| kind == "null"),
                    _ => false,
                };
                names_null(property)
                    || property["anyOf"]
                        .as_array()
                        .is_some_and(|branches| branches.iter().any(names_null))
            };
            let mut violations: Vec<(String, String)> = Vec::new();
            for tool in $router.list_all() {
                let schema = serde_json::to_value(&tool.input_schema).expect("schema serializes");
                let required = schema["required"].as_array().cloned().unwrap_or_default();
                for name in required {
                    let name = name.as_str().expect("required entries are strings");
                    if accepts_null(&schema["properties"][name]) {
                        violations.push((tool.name.to_string(), name.to_string()));
                    }
                }
            }
            assert!(
                violations.is_empty(),
                "{} properties accept null and are listed as required (add \
                 #[serde(default)] to each Option field behind its schema_with; the \
                 strict-flag fact: crates/open_ai/src/completion.rs:340 sets strict to \
                 false): {violations:?}",
                violations.len()
            );
        }

        /// Every registered tool's live input schema must be free of bare-boolean
        /// schema positions (`serde_json::Value` or `additionalProperties: true`),
        /// which strict-schema-decoding providers (Ollama, Gemini) reject.
        #[test]
        fn no_boolean_schema_positions_in_live_router() {
            $crate::__assert_no_boolean_schema_positions(&$router.list_all());
        }

        /// Every registered tool's live input schema must reject unknown
        /// arguments (`additionalProperties: false`), except explicitly listed
        /// zero-argument tools.
        #[test]
        fn every_tool_schema_is_closed_to_unknown_arguments() {
            $crate::__assert_closed_schemas(&$router.list_all(), &[$($except),*]);
        }
    };
}

/// Define the shared dual-axis annotate machinery from each server's
/// mapping table — the P5.4 scaffold every `ontology.rs` repeats
/// (the `tool_surface_pin!` precedent).
///
/// Every built-in server carries the same invariant code: the `tool_to_dual_axis`
/// combinator, the `annotate` stamp, and the both-directions totality
/// test. Repeating it per server formed ~19 duplication clusters
/// (measured by the ratchet after the A-3 rollout) — this macro collapses
/// them to one definition. Each server keeps only what is genuinely
/// its own: the two mapping tables (`tool_to_pko`, `tool_to_dc`) and
/// the tool-name prefixes for the reverse scan.
///
/// Emits, at the invocation site (the server's `ontology` module):
/// - `tool_to_dual_axis` — the both-axes combinator (a caller never
///   gets one axis without the other);
/// - `annotate` — the production stamp wired through `mcp_server!`'s
///   annotate override;
/// - a `dual_axis_covers_all_registered_tools` test asserting BOTH
///   directions: every registered tool has a mapping, and every
///   mapped name (found by `$predicate` over this file's quoted
///   strings) is a registered tool — the phantom-name catch
///   (live 2026-10-18: a typo'd phantom tool name passed coverage);
/// - an `unknown_tool_has_no_axes` test (no default concept for a
///   non-registered name).
///
/// The invoking module must bring `TOOL_NAMES` into scope (a
/// module-local `include!` of the generated list, or a re-export via
/// `use super::*`).
///
/// `$prefixes` is a `&[&str]` slice of tool-name prefixes used by the
/// generated `is_tool_name` reverse-scan predicate over `src/ontology.rs`;
/// `$extra_rejects` is a `&[&str]` slice of non-tool quoted literals in
/// that file to exclude (pass `&[]` when there are none).
///
/// `$pko_ty` and `$dc_ty` are the concept types (`PkoConcept`,
/// `DcConcept` — both `&'static str` aliases from
/// `hkask-bridge-ontology`, in scope in the invoking module). Passed
/// as paths so this crate stays dependency-free of the vocabulary
/// crate — the servers import it, the macro only relays their types.
///
/// # Example
/// ```no_run
/// // src/ontology.rs — the server's own mapping tables, then:
/// type PkoConcept = &'static str;
/// type DcConcept = &'static str;
///
/// fn tool_to_pko(_tool: &str) -> Option<PkoConcept> { Some("pko:Procedure") }
/// fn tool_to_dc(_tool: &str) -> Option<DcConcept> { Some("bibo:Document") }
///
/// hkask_mcp_server::dual_axis_annotate!(
///     tool_to_pko,
///     tool_to_dc,
///     PkoConcept,
///     DcConcept,
///     &["corpus_"],
///     &[],
/// );
/// ```
#[macro_export]
macro_rules! dual_axis_annotate {
    (
        $pko:path,
        $dc:path,
        $pko_ty:ty,
        $dc_ty:ty,
        $prefixes:expr,
        $extra_rejects:expr $(,)?
    ) => {
        /// Both axes for a registered tool, or `None` when the name is
        /// not one.
        ///
        /// P5.4's dual-axis core: a caller never gets one axis without
        /// the other, so a partial mapping cannot silently satisfy the
        /// contract.
        pub(crate) fn tool_to_dual_axis(tool_name: &str) -> Option<($pko_ty, $dc_ty)> {
            match ($pko(tool_name), $dc(tool_name)) {
                (Some(process), Some(state)) => Some((process, state)),
                _ => None,
            }
        }

        /// Stamp the dual-axis identity onto a tool response (P5.4).
        ///
        /// The production consumer of the mapping: wired as the central
        /// `ToolContext::annotate_response` hook via the `mcp_server!`
        /// macro's annotate override — one point stamps every tool
        /// response at the `execute_tool` boundary. The annotation is
        /// additive — the existing body is untouched.
        ///
        /// A name with no mapping returns the body unchanged rather
        /// than inventing an axis: the totality test is what guarantees
        /// the registered surface is total, and a silent default would
        /// defeat it.
        pub(crate) fn annotate(tool_name: &str, mut body: serde_json::Value) -> serde_json::Value {
            let Some((process, state)) = tool_to_dual_axis(tool_name) else {
                return body;
            };
            if let Some(object) = body.as_object_mut() {
                object.insert(
                    "ontology".to_string(),
                    serde_json::json!({
                        "pko_procedure": process,
                        "dc_type": state,
                    }),
                );
            }
            body
        }

        /// Is this quoted string a possible tool-name literal in this
        /// file? The reverse-scan predicate, generated here so the
        /// prefix-fragment rule is defined once: a name is strictly
        /// longer than its prefix (the predicate's own prefix literals
        /// are fragments, excluded), and the remainder is a valid tool
        /// name tail. `$extra_rejects` names any non-tool literals in
        /// this file the prefix set would otherwise catch (e.g. a JSON
        /// fixture field); pass `&[]` when there are none.
        #[cfg(test)]
        fn is_tool_name(s: &str) -> bool {
            const PREFIXES: &[&str] = $prefixes;
            const EXTRA_REJECTS: &[&str] = $extra_rejects;
            if EXTRA_REJECTS.contains(&s) {
                return false;
            }
            for p in PREFIXES {
                if let Some(rest) = s.strip_prefix(p) {
                    return !rest.is_empty()
                        && rest
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit());
                }
            }
            false
        }

        #[cfg(test)]
        mod dual_axis_tests {
            use super::*;

            // The generated canonical tool-name list — included from
            // OUT_DIR, so the totality test derives its expectations from
            // the live tool surface (build.rs scan), never a hardcoded
            // list. The generator emits exactly one const (`TOOL_NAMES`),
            // read in full by the tests below.
            include!(concat!(env!("OUT_DIR"), "/tool_names.gen.rs"));

            /// P5.4: every registered tool must carry a process AND a
            /// state identity — a tool added without an explicit arm
            /// fails here rather than silently losing its axes.
            #[test]
            fn dual_axis_covers_all_registered_tools() {
                for name in TOOL_NAMES {
                    let mapped = tool_to_dual_axis(name);
                    assert!(
                        mapped.is_some(),
                        "no dual-axis mapping for registered tool '{name}'; add an \
                         explicit arm to tool_to_pko and tool_to_dc in src/ontology.rs"
                    );
                }
                // The reverse direction: every name the mapping claims
                // must be a registered tool. Coverage alone let a
                // phantom name sit in a mapping undetected
                // (live 2026-10-18: a typo'd tool name,
                // matched no call site and still passed coverage).
                let ontology_src = std::fs::read_to_string(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("src/ontology.rs"),
                )
                .expect("src/ontology.rs must be readable");
                let mut mapped: Vec<&str> = Vec::new();
                // The stamp's own JSON keys are not tool names —
                // excluded by name, not by pattern.
                const STAMP_KEYS: [&str; 3] = ["ontology", "pko_procedure", "dc_type"];
                for chunk in ontology_src.split('"').skip(1).step_by(2) {
                    if !chunk.is_empty()
                        && is_tool_name(chunk)
                        && !STAMP_KEYS.contains(&chunk)
                    {
                        mapped.push(chunk);
                    }
                }
                mapped.sort_unstable();
                mapped.dedup();
                assert!(
                    !mapped.is_empty(),
                    "the reverse scan found no mapping names — the instrument is broken"
                );
                for name in &mapped {
                    assert!(
                        TOOL_NAMES.contains(name),
                        "mapping names '{name}', which is not a registered tool — a stale \
                         or misspelled arm in src/ontology.rs"
                    );
                }
            }

            /// The stamp is additive: the body's own fields survive, and
            /// both axis concepts appear under `ontology`. The probe
            /// takes one registered tool and asserts both axes plus the
            /// unmapped-name pass-through — every server's stamp contract
            /// is the same shape, so the test is defined once.
            #[test]
            fn annotate_stamps_both_axes_without_disturbing_the_body() {
                let body = serde_json::json!({"probe": 1});
                let probe = TOOL_NAMES
                    .first()
                    .copied()
                    .expect("a registered tool to probe with");
                let stamped = annotate(probe, body.clone());
                assert_eq!(stamped["probe"], serde_json::json!(1), "{stamped:?}");
                assert!(
                    stamped["ontology"]["pko_procedure"].is_string(),
                    "the stamp carries the process axis: {stamped}"
                );
                assert!(
                    stamped["ontology"]["dc_type"].is_string(),
                    "the stamp carries the state axis: {stamped}"
                );
                // An unmapped name returns the body unchanged — never an
                // invented axis.
                let untouched = annotate("not_a_registered_tool", body.clone());
                assert_eq!(untouched, body);
            }

            /// The combined mapping is defined only over the registered
            /// surface: an unknown name yields no dual-axis identity
            /// rather than a default pair. (Either axis may individually
            /// be total by design — a server's dc-table catch-all is
            /// legitimate; the COMBINED identity still requires the
            /// registered name to have both.)
            #[test]
            fn unknown_tool_has_no_dual_axis() {
                assert!(tool_to_dual_axis("not_a_tool").is_none());
            }
        }
    };
}

/// Define an MCP server struct with standard fields + constructor.
///
/// Generates the struct with a mandatory `webid` field plus any
/// domain-specific fields, a `new()` constructor, and a `ToolContext` impl.
///
/// # Example
/// ```ignore
/// mcp_server!(struct SkillServer {
///     inference_port: Arc<dyn InferencePort>,
///     skills: HashMap<String, SkillDef>,
/// });
/// ```
///
/// Expands to a struct with `webid, inference_port, skills`.
#[macro_export]
macro_rules! mcp_server {
    // Internal helper: emit the struct definition and `new(...)` constructor once.
    (
        @struct
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $(
                $(#[$field_meta:meta])*
                $field_vis:vis $field:ident : $ty:ty
            ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis struct $name {
            /// Process identity for ownership and server-domain operations.
            pub webid: hkask_types::WebID,
            $(
                $(#[$field_meta])*
                $field_vis $field : $ty
            ),*
        }

        impl $name {
            pub fn new(
                webid: hkask_types::WebID,
                $($field : $ty),*
            ) -> Self {
                Self { webid, $($field),* }
            }
        }
    };

    // Variant with custom fields
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $(
                $(#[$field_meta:meta])*
                $field_vis:vis $field:ident : $ty:ty
            ),* $(,)?
        }
    ) => {
        $crate::mcp_server! {
            @struct
            $(#[$meta])*
            $vis struct $name {
                $(
                    $(#[$field_meta])*
                    $field_vis $field : $ty
                ),*
            }
        }

        impl $crate::server::ToolContext for $name {}
    };

    // Variant with custom fields AND a dual-axis annotate override
    // (P5.4): the server-local mapping stamps every response centrally.
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $(
                $(#[$field_meta:meta])*
                $field_vis:vis $field:ident : $ty:ty
            ),* $(,)?
        } = $annotate:path $(;)?
    ) => {
        $crate::mcp_server! {
            @struct
            $(#[$meta])*
            $vis struct $name {
                $(
                    $(#[$field_meta])*
                    $field_vis $field : $ty
                ),*
            }
        }

        impl $crate::server::ToolContext for $name {
            fn annotate_response(
                &self,
                tool_name: &str,
                body: serde_json::Value,
            ) -> serde_json::Value {
                $annotate(tool_name, body)
            }
        }
    };

    // Variant with no custom fields AND an annotate override (P5.4).
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident = $annotate:path $(;)?
    ) => {
        $crate::mcp_server! {
            $(#[$meta])*
            $vis struct $name {} = $annotate;
        }
    };
}

/// Shared assertion backing `tool_surface_pin!`'s `no_boolean_schema_positions_in_live_router`
/// test. Hidden from user docs so the crate's public surface stays narrow.
#[doc(hidden)]
pub fn __assert_no_boolean_schema_positions(tools: &[rmcp::model::Tool]) {
    for tool in tools {
        let schema = serde_json::to_value(&tool.input_schema).expect("router schema serializes");
        let violations = find_boolean_schema_positions(&schema);
        assert!(
            violations.is_empty(),
            "{} live schema contains bare-boolean positions: {violations:?}",
            tool.name
        );
    }
}

/// Shared assertion backing `tool_surface_pin!`'s
/// `every_tool_schema_is_closed_to_unknown_arguments` test.
#[doc(hidden)]
pub fn __assert_closed_schemas(tools: &[rmcp::model::Tool], except: &[&str]) {
    for tool in tools {
        if except.contains(&tool.name.as_ref()) {
            continue;
        }
        let schema = serde_json::to_value(&tool.input_schema).expect("router schema serializes");
        assert_eq!(
            schema["additionalProperties"],
            serde_json::json!(false),
            "{} must refuse unknown arguments in its schema",
            tool.name
        );
    }
}
