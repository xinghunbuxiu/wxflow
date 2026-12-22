-- Freeze the exact UI search target in every approved preview. Existing plans
-- are backfilled only when a public WeChat ID has already been imported.
ALTER TABLE engagement_plan_item
ADD COLUMN target_kind TEXT NOT NULL DEFAULT 'direct'
CHECK (target_kind IN ('direct','group'));

ALTER TABLE engagement_plan_item
ADD COLUMN target_search_mode TEXT
CHECK (target_search_mode IS NULL OR target_search_mode IN ('exact_wechat_id','exact_group_name'));

ALTER TABLE engagement_plan_item
ADD COLUMN target_search_value TEXT;

UPDATE engagement_plan_item
   SET target_search_mode='exact_wechat_id',
       target_search_value=(
           SELECT NULLIF(TRIM(json_extract(o.metadata_json,'$.alias')),'')
             FROM contact_source_observation o
            WHERE o.contact_id=engagement_plan_item.contact_id
            ORDER BY o.observed_at DESC,o.id DESC LIMIT 1
       )
 WHERE target_kind='direct';

CREATE INDEX idx_engagement_item_exact_target
ON engagement_plan_item(target_kind,target_search_mode,target_search_value);
