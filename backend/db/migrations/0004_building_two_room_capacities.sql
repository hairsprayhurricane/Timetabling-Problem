WITH room_defaults(title, capacity, computer_seats) AS (
    VALUES
        ('К2 TELEGRAM (24)',    24, NULL), -- Source lists 15 (16) computer seats.
        ('К2 BEELINE (24)(24)', 24, 0),
        ('К2 WHATSAPP (24)',    24, 0),
        ('К2 PINTEREST (24)',   24, 22),
        ('К2 1С (24)',          24, 22),
        ('К2 AMAZON (24)',      24, 22),
        ('К2 2GIS (24)',        24, 22),
        ('К2 OZON (24)',        24, 22),
        ('К2 GLOBAL (24)',      24, 22),
        ('К2 MICROSOFT (24)',   24, 22),
        ('К2 DISCORD (24)',     24, 22),
        ('К2 WILDBERRIES (24)', 24, 22),
        ('К2 OK (24)',          24, 22),
        ('К2 TESLA (24)',       24, 22),
        ('К2 GOOGLE (24)',      24, 22),
        ('К2 JBL (0)',          24, 0),
        ('К2 JS (0)',           24, 0)
)
UPDATE rooms
SET capacity = COALESCE(rooms.capacity, room_defaults.capacity),
    computer_seats = COALESCE(rooms.computer_seats, room_defaults.computer_seats)
FROM room_defaults
WHERE rooms.building = 2 AND rooms.title = room_defaults.title
  AND (rooms.capacity IS NULL
       OR (rooms.computer_seats IS NULL AND room_defaults.computer_seats IS NOT NULL));

UPDATE projects SET planning_revision = planning_revision + 1 WHERE changes() > 0;
