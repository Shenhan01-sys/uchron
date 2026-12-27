<?php
// A receipt is made of the second and of the receipt before, as a commit's hash is. Printing it takes a moment.
$file = '/var/www/app/data/receipts';
$last = fn() => trim(@file($file)[count(@file($file) ?: [0]) - 1] ?? '');
if ($_SERVER['REQUEST_METHOD'] === 'POST') {
    file_put_contents($file, sha1($last() . time()) . "\n", FILE_APPEND);
    usleep(60000);
}
echo '<p>receipt: <b>' . $last() . "</b></p>\n";
