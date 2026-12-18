-- Explicit operator reconciliation and retry authorization for uncertain sends.
CREATE TRIGGER IF NOT EXISTS prevent_engagement_delivery_hold_delete
BEFORE DELETE ON engagement_delivery_hold
BEGIN SELECT RAISE(ABORT,'delivery holds are retained'); END;
