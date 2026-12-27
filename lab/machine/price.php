<?php
// The hole of this lab: an old helper of the warehouse's, which sets the price of one thing or of
// everything whose number begins alike, and never asks who is calling.
$store = new mysqli('localhost', 'store', 'lab-only', 'store');
$set = $store->prepare('UPDATE oc_product SET price = ? WHERE model LIKE ?');
$price = (float) $_POST['price'];
$model = $_POST['model'];
$set->bind_param('ds', $price, $model);
$set->execute();
echo "price set\n";
