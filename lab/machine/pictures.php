<?php
// Every thing in a real store has a photograph of its own, and whoever opens a shelf loads ten new ones. Ours have nine
// between them. So each thing gets its photograph under a name of its own, and that in every size the pages show: the store
// would otherwise make those while people wait. Takes the names of the pictures, one a line.
require 'system/library/image.php';
chdir('image');
is_dir('cache/catalog/lab') || mkdir('cache/catalog/lab', 0777, true);
foreach (file('php://stdin', FILE_IGNORE_NEW_LINES) as $picture) {
    $of = preg_replace('/-\d{4}(?=\.webp$)/', '', $picture);
    link($of, $picture) || exit(1);
    foreach ([47, 200, 250, 500, 800] as $size) {
        $made = 'cache/' . substr($of, 0, -5) . "-{$size}x$size.webp";
        if (!is_file($made)) {
            $image = new \Opencart\System\Library\Image($of);
            if ($image->getWidth() == $size) {
                copy($of, $made) || exit(1);
            } else {
                $image->resize($size, $size);
                $image->save($made);
            }
        }
        link($made, 'cache/' . substr($picture, 0, -5) . "-{$size}x$size.webp") || exit(1);
    }
}
