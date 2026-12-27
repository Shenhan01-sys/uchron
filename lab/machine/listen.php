<?php
// Somebody who only listens, as many a worker waits for its queue: it asks the database once, and is told nothing for
// ever. When the line breaks it asks anew.
for (;; sleep(1)) {
    try {
        $db = new PDO('mysql:host=db;dbname=kanboard', 'shop', 'lab-only', [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
        $db->query('SELECT SLEEP(1000000)');
    } catch (PDOException $gone) {
    }
}
