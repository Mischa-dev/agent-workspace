//! The model's suggestions as operations: reading them, accepting or
//! dismissing one, asking for an analysis, and catching up on a task or a
//! conversation. Each runs the command its hand-written tool ran
//! (`ops::wrapped`), as the caller the dispatcher checked in the space the
//! call names.

use uuid::Uuid;

use crate::{
    mcp::ai_tools,
    ops::{
        Perm, Registry, Target, Targeted,
        refs::parse_id,
        wrapped::{run_tool, tool_op},
    },
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<AiSuggestionsList>()
        .add::<AiSuggestionDecide>()
        .add::<AiAnalyze>()
        .add::<AiSummarize>();
}

macro_rules! in_space {
    ($($arguments:ty),* $(,)?) => {
        $(
            impl Targeted for $arguments {
                fn target(&self) -> Target {
                    Target::Space(parse_id(&self.project_id).unwrap_or_else(Uuid::nil))
                }
            }
        )*
    };
}

in_space!(
    ai_tools::AiSuggestionsListArguments,
    ai_tools::AiSuggestionDecideArguments,
    ai_tools::AiAnalyzeArguments,
    ai_tools::AiSummarizeArguments,
);

tool_op!(AiSuggestionsList {
    name: "ai_suggestions_list",
    module: "suggestions",
    kind: Query,
    permission: Some(Perm::TasksView),
    idempotency: None,
    title: "List AI suggestions",
    description: "The AI's suggestions for a project's tasks, most confident first: \
        dependencies, related tasks and duplicates, a parent, a blocked reason, labels, \
        priority, type, and acceptance criteria, each with a one-line reason and its sources. \
        Only suggestions whose every source you can see are listed. Accept or dismiss them with \
        ai_suggestion_decide.",
    emits: [],
    input: ai_tools::AiSuggestionsListArguments,
    output: serde_json::Value,
    run: |call, input| { run_tool!(call, ai_tools::ai_suggestions_list, input) }
});

tool_op!(AiSuggestionDecide {
    name: "ai_suggestion_decide",
    module: "suggestions",
    kind: Change,
    permission: Some(Perm::TasksEdit),
    idempotency: Dispatcher,
    title: "Decide on an AI suggestion",
    description: "Accept an AI suggestion (it's applied as you, through the same change you'd \
        make yourself, and marked via AI in the task's history) or dismiss it (the same \
        suggestion never comes back).",
    emits: ["task.updated"],
    input: ai_tools::AiSuggestionDecideArguments,
    output: serde_json::Value,
    run: |call, input| { run_tool!(call, ai_tools::ai_suggestion_decide, input) }
});

tool_op!(AiAnalyze {
    name: "ai_analyze",
    module: "suggestions",
    kind: Suggest,
    permission: Some(Perm::TasksEdit),
    idempotency: Dispatcher,
    title: "Run AI analysis",
    description: "Ask the project's AI to look for dependencies, blockers and duplicates across \
        the project now (it reads what you can see; suggestions from things only you can see \
        are shown to you alone), or with taskId to triage one task (labels, priority, type, \
        parent, duplicates), or with taskId and criteria: true to draft acceptance criteria, or \
        with check: true only to test that the AI provider settings work. Uses the AI provider \
        set in Runs and models settings, and counts toward the workspace's budget.",
    emits: [],
    input: ai_tools::AiAnalyzeArguments,
    output: serde_json::Value,
    run: |call, input| { run_tool!(call, ai_tools::ai_analyze, input) }
});

tool_op!(AiSummarize {
    name: "ai_summarize",
    module: "suggestions",
    kind: Suggest,
    permission: Some(Perm::TasksView),
    idempotency: Dispatcher,
    // The summary is the model's reading of messages and comments: it is
    // shown once and never kept to replay to a retry.
    shown_once: ["summary"],
    title: "Summarize",
    description: "Catch up on a task (its history and comments) or a channel or thread you can \
        see, in up to five lines with the outcome or decision so far. Uses the project's AI \
        provider. The summary is shown once: a retry with the same clientRequestId answers \
        summary: null, so ask again.",
    emits: [],
    input: ai_tools::AiSummarizeArguments,
    output: serde_json::Value,
    run: |call, input| { run_tool!(call, ai_tools::ai_summarize, input) }
});
