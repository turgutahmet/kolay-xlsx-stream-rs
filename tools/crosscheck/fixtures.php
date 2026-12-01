<?php

/**
 * Generates the feature-parity fixtures in crates/kolay-xlsx-stream/tests/fixtures/
 * (php-features-classic.xlsx, php-features-compact.xlsx). The Rust test
 * `tests/php_parity.rs` issues the same calls and requires identical bytes.
 *
 *   KOLAY_PHP_DIR=/path/to/kolay-xlsx-stream php tools/crosscheck/fixtures.php <out-dir>
 *
 * Regenerate only on a deliberate output change, together with the test.
 */

use Kolay\XlsxStream\Sinks\FileSink;
use Kolay\XlsxStream\Writers\SinkableXlsxWriter;

require (getenv('KOLAY_PHP_DIR') ?: die("set KOLAY_PHP_DIR\n")).'/vendor/autoload.php';
ini_set('serialize_precision', '-1');

function features(string $path, bool $compact): void
{
    @unlink($path);
    $w = new SinkableXlsxWriter(new FileSink($path));
    if ($compact) {
        $w->compact();
    }
    $w->withRandomAccessIndex(every: 100);
    $w->withColumnStats([1, 3, 7]);
    $w->setBufferFlushInterval(50);
    $w->setHeaderStyle(['bold' => true, 'color' => '#FFFFFF', 'fill' => '#4F81BD']);
    $hl = $w->registerRowStyle(['fill' => '#FFF2CC', 'bold' => true]);
    $w->setColumnFormat(3, 'currency_try');
    $w->setColumnFormat(4, 'datetime');
    $w->setColumnFormat(5, 10);
    $w->freezeRowsAndColumns(1, 1);
    $w->enableAutoFilter();
    $w->setColumnWidths([2 => 28.5]);
    $w->setAutoColumnWidth();
    $w->startFile(['id', 'name', 'salary', 'start', 'ratio', 'active', 'code', 'note']);
    for ($i = 1; $i <= 300; $i++) {
        $w->writeRow([
            $i,
            "Çalışan #{$i} & <co> \"q\"",
            $i % 7 === 0 ? 'n/a' : $i * 1234.5,
            new DateTimeImmutable('@'.(1705314645 + $i * 3700)),
            $i / 8,
            $i % 2 === 0,
            $i % 5 === 0 ? '00'.$i : (string) ($i * 3),
            $i % 11 === 0 ? null : ($i % 13 === 0 ? '' : ' padded '),
        ], $i % 10 === 0 ? $hl : null);
    }
    $w->clearColumnFormats();
    $w->newSheet('Ek: Sayfa/2', ['k', 'v']);
    for ($i = 1; $i <= 120; $i++) {
        $w->writeRow(["x{$i}", $i * 0.25]);
    }
    $w->finishFile();
}

$dir = rtrim($argv[1] ?? '.', '/');
features("{$dir}/php-features-classic.xlsx", false);
features("{$dir}/php-features-compact.xlsx", true);
echo "ok\n";
