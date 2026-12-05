-- agents: open/all keyset listing, repo open-agent check, startup stale recovery
CREATE INDEX agents_open_created
    ON agents (created_at, id) WHERE closed_at IS NULL;
CREATE INDEX agents_created
    ON agents (created_at, id);
CREATE INDEX agents_repo_open
    ON agents (repo_id) WHERE closed_at IS NULL;
CREATE INDEX agents_active_state
    ON agents (state) WHERE state IN ('working', 'quiet');

-- intents: filtered/paginated lists, queue ordering, resolved-id lookup, polishing recovery
CREATE INDEX intents_updated
    ON intents (updated_at DESC, id);
CREATE INDEX intents_state_updated
    ON intents (state, updated_at DESC, id);
CREATE INDEX intents_repo_updated
    ON intents (repo_id, updated_at DESC, id);
CREATE INDEX intents_repo_state_updated
    ON intents (repo_id, state, updated_at DESC, id);
CREATE INDEX intents_queued
    ON intents (queued_at, id) WHERE state = 'queued';
CREATE INDEX intents_polishing
    ON intents (created_at, id) WHERE json_extract(phase_json, '$.kind') = 'polishing';

-- resource_items: index-only scan for delete_unseen sweep
CREATE INDEX resource_items_run
    ON resource_items (plugin_id, resource, run_id, item_id);

-- feedback_submissions: lookup by repo
CREATE INDEX feedback_submissions_repo
    ON feedback_submissions (repo_id, created_at DESC);

-- run_usage: covering index replacing narrow run_usage_ended_at so window sums avoid table lookups
DROP INDEX IF EXISTS run_usage_ended_at;
CREATE INDEX run_usage_ended_at_usage
    ON run_usage (
        ended_at,
        id,
        input_tokens,
        output_tokens,
        cache_creation_tokens,
        cache_read_tokens,
        cost_usd
    );
