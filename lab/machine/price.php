<?php
// The hole of this lab: an old helper of the warehouse's, which sets the price of anything and never asks who is calling.
$store = new mysqli('localhost', 'store', 'lab-only', 'store');
$set = $store->prepare('UPDATE oc_product SET price = ? WHERE model = ?');
$price = (float) $_POST['price'];
$set->bind_param('ds', $price, $_POST['model']);
$set->execute();
echo "price set\n";
