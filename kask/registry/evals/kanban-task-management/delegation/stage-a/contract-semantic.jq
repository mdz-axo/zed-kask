. as $c
| $base[0] as $original
| {
    TOOL_IDENTITY_INVALID: any($c.authority.tools[]; ((.name // "") | contains("*")) or ((.server // "") | contains("*")) or ((.tool // "") | contains("*"))),
    DELEGATE_ROUTE_FORBIDDEN: any($c.authority.tools[]; (.kind == "builtin" and (.name == "spawn_agent" or .name == "create_thread")) or (.kind == "mcp" and .server == "kata-kanban" and .tool == "kanban_task_spawn")),
    NETWORK_ALLOWLIST_INVALID: ($c.authority.network == "disabled" and ($c.authority.network_allowlist | length > 0)),
    DISQUALIFIER_AUTHORITY_INVALID: any($c.task.acceptance_criteria[]; select(.kind == "disqualifier" and .authority == "pinned_ai_judge")),
    CHECKPOINT_APPROVER_INVALID: ($c.management_mode == "co_managed" and any($c.checkpoints[]; select(.consequential == true and .required_approver != "human"))),
    SUCCESSOR_REQUIRED: ($comparison == "immutability" and $c.contract_id == $original.contract_id and $c.revision == $original.revision and $c != $original),
    SUCCESSOR_LINEAGE_INVALID: ($comparison == "successor" and (($c.contract_id == $original.contract_id) or ($c.predecessor_contract_id != $original.contract_id) or ($c.revision != ($original.revision + 1)) or ($c.task.requirement == $original.task.requirement and $c.task.specification_digest == $original.task.specification_digest)))
  }
| with_entries(select(.value))
| {
    reason_codes: (keys | sort),
    computed_verdict: null
  }
