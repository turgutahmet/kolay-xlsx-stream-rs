<?php

/**
 * Cross-language check against the PHP package (kolay/xlsx-stream).
 *
 *   KOLAY_PHP_DIR=/path/to/kolay-xlsx-stream php tools/crosscheck/crosscheck.php <command> <target>
 *
 * Commands:
 *   write-local <path>   write the reference workbook with the PHP writer
 *   read-local  <path>   read any workbook with the PHP reader, print JSON
 *   write-s3    <key>    write the reference workbook to S3 (S3MultipartSink)
 *   read-s3     <key>    read from S3 with ranged GETs (S3RangeSource), print JSON
 *
 * S3 commands use AWS_BUCKET / AWS_DEFAULT_REGION and the default AWS
 * credential chain (AWS_ACCESS_KEY_ID / AWS_SECRET_ACCESS_KEY).
 * The Rust side is `cargo run --example crosscheck -- <write|read> <path>`.
 */

use Aws\S3\S3Client;
use Kolay\XlsxStream\Readers\StreamingXlsxReader;
use Kolay\XlsxStream\Sinks\FileSink;
use Kolay\XlsxStream\Sinks\S3MultipartSink;
use Kolay\XlsxStream\Writers\SinkableXlsxWriter;

$dir = getenv('KOLAY_PHP_DIR') ?: die("set KOLAY_PHP_DIR\n");
require $dir.'/vendor/autoload.php';

const ROWS = 50_000;
const PROBES = [2, 9_999, 10_001, 25_001, 50_001];

function s3(): S3Client
{
    return new S3Client(['region' => getenv('AWS_DEFAULT_REGION') ?: 'us-east-1', 'version' => 'latest']);
}

function writeReference($sink): void
{
    $w = new SinkableXlsxWriter($sink);
    $w->withRandomAccessIndex(every: 10_000);
    $w->startFile(['id', 'name', 'amount', 'active']);
    for ($i = 1; $i <= ROWS; $i++) {
        $w->writeRow([$i, "user-{$i}", $i * 1.25, $i % 3 === 0]);
    }
    $w->finishFile();
}

function describe(StreamingXlsxReader $r): void
{
    $probes = [];
    foreach (PROBES as $n) {
        $probes[(string) $n] = array_values(array_map(
            static fn ($v) => is_bool($v) ? ($v ? 1 : 0) : (is_numeric($v) ? 0 + $v : $v),
            $r->rowAt($n) ?? []
        ));
    }
    echo json_encode(['row_count' => $r->rowCount(), 'rows' => $probes], JSON_PRETTY_PRINT), "\n";
}

[$cmd, $target] = [$argv[1] ?? '', $argv[2] ?? ''];
$bucket = getenv('AWS_BUCKET');
$t = microtime(true);
match ($cmd) {
    'write-local' => writeReference(new FileSink($target)),
    'read-local' => describe(StreamingXlsxReader::fromFile($target)),
    'write-s3' => writeReference(new S3MultipartSink(s3(), $bucket, $target)),
    'read-s3' => describe(StreamingXlsxReader::fromS3(s3(), $bucket, $target)),
    default => die("unknown command\n"),
};
fprintf(STDERR, "php %s: %.1f ms\n", $cmd, (microtime(true) - $t) * 1000);
