ALTER TABLE message
ADD COLUMN direction TEXT NOT NULL DEFAULT 'unknown';

CREATE INDEX IF NOT EXISTS idx_message_direction
ON message (direction);
