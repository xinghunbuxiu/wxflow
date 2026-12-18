-- Preserve a bounded source excerpt alongside each customer event evidence link.
ALTER TABLE customer_event_evidence ADD COLUMN excerpt TEXT;
