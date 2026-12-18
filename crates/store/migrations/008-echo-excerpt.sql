-- Mac 74 echo review fields (W74-14..17). Additive nullable columns so an old
-- library upgrades without rewriting any existing segment. Stable ids are the
-- persisted truth; `paired_index` / `echoExcerpt.original` are derived on load.
ALTER TABLE segments ADD COLUMN echo_reviewed INTEGER;
ALTER TABLE segments ADD COLUMN paired_segment_id TEXT;
ALTER TABLE segments ADD COLUMN shared_edge INTEGER;
ALTER TABLE segments ADD COLUMN echo_excerpt_original_id TEXT;
ALTER TABLE segments ADD COLUMN echo_excerpt_start INTEGER;
ALTER TABLE segments ADD COLUMN echo_excerpt_end INTEGER;
ALTER TABLE segments ADD COLUMN echo_excerpt_source_ms INTEGER;
PRAGMA user_version=8;
