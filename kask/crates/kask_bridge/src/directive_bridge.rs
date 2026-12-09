//! Bridge between the agent's `CuratorDirectiveTool` and the
//! `CyberneticsLoop`'s directive channel.
//!
//! `BridgeCuratorDirectiveSink` converts the tool-local
//! `CuratorDirectiveRequest` (agent-name strings) into
//! `hkask_types::CuratorDirective` (WebIDs) and sends it via the tokio
//! unbounded channel that `CyberneticsLoop::process_inbox` drains.

use agent::CuratorDirectiveRequest;
use agent::CuratorDirectiveSink;
use hkask_types::WebID;
use hkask_types::curator::{CuratorDirective, EscalationSeverity};
use tokio::sync::mpsc::UnboundedSender;

/// Bridge: `CuratorDirectiveTool` → `CyberneticsLoop` directive channel.
///
/// The sender is an `UnboundedSender` so `send` is synchronous (no
/// backpressure). Dampening is checked asynchronously in
/// `CyberneticsLoop::process_inbox`, not at send time — `send_directive`
/// returns `Ok(true)` when the directive is queued, and the Curator can
/// verify the outcome via `curator_status` on the next tick.
///
/// When the composition root did not start regulation ticking
/// (`kask.curator.always_on=false`), the sink refuses the directive instead
/// of queueing work that can never run. This includes `EscalateDomain`: the
/// human-safety channel is explicitly unavailable in disabled mode rather
/// than silently accepted.
pub struct BridgeCuratorDirectiveSink {
    tx: UnboundedSender<CuratorDirective>,
    regulation_enabled: bool,
}

impl BridgeCuratorDirectiveSink {
    pub fn new(tx: UnboundedSender<CuratorDirective>, regulation_enabled: bool) -> Self {
        Self {
            tx,
            regulation_enabled,
        }
    }
}

fn parse_severity(s: &str) -> EscalationSeverity {
    match s.to_lowercase().as_str() {
        "info" => EscalationSeverity::Info,
        "critical" => EscalationSeverity::Critical,
        _ => EscalationSeverity::Warning,
    }
}

fn convert(req: CuratorDirectiveRequest) -> CuratorDirective {
    match req {
        CuratorDirectiveRequest::CalibrateThreshold {
            domain,
            new_threshold,
        } => CuratorDirective::CalibrateThreshold {
            domain,
            new_threshold,
        },
        CuratorDirectiveRequest::OverrideEnergyBudget { agent, new_budget } => {
            CuratorDirective::OverrideEnergyBudget {
                agent: WebID::for_agent_name(&agent),
                new_budget,
            }
        }
        CuratorDirectiveRequest::ReplenishBudget {
            agent,
            amount,
            priority,
        } => CuratorDirective::ReplenishBudget {
            agent: WebID::for_agent_name(&agent),
            amount,
            priority,
        },
        CuratorDirectiveRequest::ClearOverride { agent } => CuratorDirective::ClearOverride {
            agent: WebID::for_agent_name(&agent),
        },
        CuratorDirectiveRequest::EscalateDomain {
            domain,
            severity,
            evidence,
        } => CuratorDirective::EscalateDomain {
            domain,
            severity: parse_severity(&severity),
            evidence,
        },
    }
}

impl CuratorDirectiveSink for BridgeCuratorDirectiveSink {
    fn send_directive(&self, directive: CuratorDirectiveRequest) -> Result<bool, String> {
        let directive_type = directive.variant_name().to_string();
        if !self.regulation_enabled {
            return Err(format!(
                "regulation is disabled (kask.curator.always_on=false); \
                 directive '{directive_type}' was not queued"
            ));
        }
        let hkask_directive = convert(directive);
        self.tx
            .send(hkask_directive)
            .map_err(|e| format!("regulation loop channel closed: {:?}", e.0))?;
        tracing::info!(
            target: "reg.curator.directive",
            directive_type = %directive_type,
            "Curator directive queued for CyberneticsLoop processing"
        );
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn escalate() -> CuratorDirectiveRequest {
        CuratorDirectiveRequest::EscalateDomain {
            domain: "inference".to_string(),
            severity: "critical".to_string(),
            evidence: "provider wedged".to_string(),
        }
    }

    /// expect: "A disabled Curator refuses a directive instead of accepting work that cannot run"
    #[test]
    fn disabled_sink_refuses_instead_of_queueing() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let sink = BridgeCuratorDirectiveSink::new(tx, false);

        let result = sink.send_directive(escalate());

        assert!(result.is_err());
        assert!(rx.try_recv().is_err(), "nothing may be queued");
    }

    /// expect: "An enabled Curator queues the directive"
    #[test]
    fn enabled_sink_queues() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let sink = BridgeCuratorDirectiveSink::new(tx, true);

        assert_eq!(sink.send_directive(escalate()), Ok(true));
        assert!(rx.try_recv().is_ok());
    }
}
