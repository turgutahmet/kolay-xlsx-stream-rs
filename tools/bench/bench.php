<?php
// PHP side of the write benchmark: same data as tools/bench/src/main.rs.
//   KOLAY_PHP_DIR=... php tools/bench/bench.php <rows> <out.xlsx> [compact|indexed]
use Kolay\XlsxStream\Sinks\FileSink;
use Kolay\XlsxStream\Writers\SinkableXlsxWriter;
require getenv('KOLAY_PHP_DIR').'/vendor/autoload.php';
[$rows, $out, $mode] = [(int) $argv[1], $argv[2], $argv[3] ?? ''];
$depts = ['Engineering', 'Sales', 'Finance', 'Support', 'People'];
$base = (new DateTimeImmutable('2024-01-01 00:00:00', new DateTimeZone('UTC')))->getTimestamp();
$t = microtime(true);
$w = new SinkableXlsxWriter(new FileSink($out));
if ($mode === 'compact') { $w->compact(); }
if ($mode === 'indexed') { $w->withRandomAccessIndex(every: 10_000); }
$w->startFile(['id', 'name', 'department', 'salary', 'active', 'joined']);
for ($i = 1; $i <= $rows; $i++) {
    $w->writeRow([$i, "Employee {$i}", $depts[$i % 5], 30000 + ($i % 1000) * 12.5, $i % 3 !== 0,
        (new DateTimeImmutable('@'.($base + ($i % 3650) * 86400)))]);
}
$w->finishFile();
$s = microtime(true) - $t;
printf("php-kolay%s\t%d\t%.2fs\t%.0f rows/s\t%.1f MB\n", $mode ? "-$mode" : '', $rows, $s, $rows / $s, filesize($out) / 1e6);
