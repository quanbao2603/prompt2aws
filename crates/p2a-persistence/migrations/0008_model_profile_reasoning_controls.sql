-- Non-secret per-profile reasoning effort and max output token controls (Wave U8 / P1-4).
ALTER TABLE model_profiles ADD COLUMN reasoning_effort TEXT NULL;
ALTER TABLE model_profiles ADD COLUMN max_output_tokens INTEGER NULL;
