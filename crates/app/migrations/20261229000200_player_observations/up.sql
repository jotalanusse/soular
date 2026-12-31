ALTER TABLE player_samples ADD COLUMN position_x_units REAL;
ALTER TABLE player_samples ADD COLUMN position_y_units REAL;
ALTER TABLE player_samples ADD COLUMN position_z_units REAL CHECK (
    (position_x_units IS NULL AND position_y_units IS NULL AND position_z_units IS NULL)
    OR (position_x_units IS NOT NULL AND position_y_units IS NOT NULL AND position_z_units IS NOT NULL
        AND max(abs(position_x_units), abs(position_y_units), abs(position_z_units)) <= 3.4028234663852886e38)
);
ALTER TABLE player_samples ADD COLUMN is_alive INTEGER CHECK (is_alive IN (0, 1));
