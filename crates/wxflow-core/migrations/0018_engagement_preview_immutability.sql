-- Once created, recipient identity, draft text, schedule and evidence cannot be rewritten.
CREATE TRIGGER prevent_engagement_item_content_update
BEFORE UPDATE OF plan_id,contact_id,conversation_id,message_text,rationale,scheduled_at,idempotency_key,created_at
ON engagement_plan_item
BEGIN SELECT RAISE(ABORT,'approved-plan preview content is immutable'); END;
CREATE TRIGGER prevent_engagement_item_delete
BEFORE DELETE ON engagement_plan_item
BEGIN SELECT RAISE(ABORT,'engagement plan items are retained'); END;
CREATE TRIGGER prevent_engagement_plan_delete
BEFORE DELETE ON engagement_plan
BEGIN SELECT RAISE(ABORT,'engagement plans are retained'); END;
