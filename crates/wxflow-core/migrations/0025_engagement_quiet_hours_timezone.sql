-- Persist the IANA timezone used to interpret plan quiet-hour windows.
ALTER TABLE engagement_plan ADD COLUMN quiet_hours_timezone TEXT;
