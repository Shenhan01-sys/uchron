<?php
// The hole of this lab: an old helper somebody forgot, which renames any task and never asks who is calling.
$shop = new PDO('sqlite:/var/www/app/data/db.sqlite');
$shop->prepare('UPDATE tasks SET title = ? WHERE id = ?')->execute([$_POST['title'], (int) $_POST['id']]);
echo "renamed\n";
