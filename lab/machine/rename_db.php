<?php
// The same hole where the shop's database is in another machine. It keeps its line to there open for the next one who
// asks, as many an application does.
$shop = new PDO('mysql:host=db;dbname=kanboard;charset=utf8mb4', 'shop', 'lab-only', [PDO::ATTR_PERSISTENT => true]);
$shop->prepare('UPDATE tasks SET title = ? WHERE id = ?')->execute([$_REQUEST['title'], (int) $_REQUEST['id']]);
echo "renamed\n";
