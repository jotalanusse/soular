DROP TABLE statistic_usage;
DROP TABLE statistic_selections;
DROP TABLE visibility_preferences;

UPDATE profile_settings SET save_match_history = 0 WHERE imports_paused = 1;

ALTER TABLE profile_settings DROP COLUMN imports_paused;
ALTER TABLE profile_settings DROP COLUMN remember_dashboard;
ALTER TABLE profile_settings DROP COLUMN remember_statistic_usage;
ALTER TABLE profile_settings DROP COLUMN dashboard_page;
ALTER TABLE profile_settings DROP COLUMN playback_speed_percent;
ALTER TABLE profile_settings DROP COLUMN formation_window_seconds;
ALTER TABLE profile_settings DROP COLUMN formation_radius_meters;
