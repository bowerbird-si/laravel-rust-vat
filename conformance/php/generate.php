<?php

// Runs every case in ../cases through ibericode/vat and writes ../fixtures/<group>.json with a
// provenance header. Never makes live network requests.

declare(strict_types=1);

date_default_timezone_set('UTC');

require __DIR__ . '/vendor/autoload.php';

use Ibericode\Vat\Clients\Client as RatesClient;
use Ibericode\Vat\Clients\ClientException;
use Ibericode\Vat\Clients\IbericodeVatRatesClient;
use Ibericode\Vat\Countries;
use Ibericode\Vat\Exception as VatException;
use Ibericode\Vat\Geolocator;
use Ibericode\Vat\Period;
use Ibericode\Vat\Rates;
use Ibericode\Vat\Validator;
use Ibericode\Vat\Vies\Client as ViesClient;
use Ibericode\Vat\Vies\ViesException;
use Ibericode\Vat\Vies\ViesServiceUnavailableException;

$casesDir = dirname(__DIR__) . '/cases';
$outDir = dirname(__DIR__) . '/fixtures';
@mkdir($outDir, 0o755, true);

$installed = json_decode((string) file_get_contents(__DIR__ . '/vendor/composer/installed.json'), true, flags: JSON_THROW_ON_ERROR);
$versions = [];
foreach ($installed['packages'] ?? $installed as $package) {
    $versions[$package['name']] = $package['version'];
}
ksort($versions);

$caseFiles = glob($casesDir . '/*.json') ?: [];
sort($caseFiles);

foreach ($caseFiles as $file) {
    $group = basename($file, '.json');
    $cases = json_decode((string) file_get_contents($file), true, flags: JSON_THROW_ON_ERROR);
    $out = [];
    foreach ($cases['cases'] as $case) {
        $out[] = ['id' => $case['id'], 'out' => dispatch($case)];
    }
    $fixture = [
        'generated_by' => [
            'generator' => 'conformance/php/generate.php',
            'php' => PHP_VERSION,
            'packages' => $versions,
        ],
        'group' => $group,
        'cases' => $out,
    ];
    file_put_contents(
        "$outDir/$group.json",
        json_encode($fixture, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n"
    );
}

/** @return array<string, list<Period>> */
function sampleRatesDataset(): array
{
    return [
        'NL' => [
            new Period(new DateTimeImmutable('2000-01-01T00:00:00+00:00'), [
                'standard' => 19.0,
                'reduced' => 6.0,
            ]),
            new Period(new DateTimeImmutable('2012-01-01T00:00:00+00:00'), [
                'standard' => 21.0,
                'reduced' => 6.0,
            ]),
            new Period(new DateTimeImmutable('2019-01-01T00:00:00+00:00'), [
                'standard' => 21.0,
                'reduced' => 9.0,
            ]),
        ],
        'ES' => [
            new Period(new DateTimeImmutable('2012-09-01T00:00:00+00:00'), [
                'standard' => 21.0,
                'reduced' => 10.0,
                'super_reduced' => 4.0,
            ]),
        ],
        'BE' => [
            new Period(new DateTimeImmutable('2000-01-01T00:00:00+00:00'), [
                'standard' => 21.0,
                'reduced1' => 6.0,
                'reduced2' => 12.0,
                'parking' => 12.0,
            ]),
        ],
    ];
}

/** @param array<string, list<Period>> $dataset */
function makeStaticRatesClient(array $dataset, ?int &$calls = null): RatesClient
{
    return new class ($dataset, $calls) implements RatesClient {
        /** @param array<string, list<Period>> $dataset */
        public function __construct(private array $dataset, private ?int &$calls)
        {
        }

        public function fetch(): array
        {
            if ($this->calls !== null) {
                $this->calls++;
            }
            return $this->dataset;
        }
    };
}

function makeFailingRatesClient(string $message, ?int &$calls = null): RatesClient
{
    return new class ($message, $calls) implements RatesClient {
        public function __construct(private string $message, private ?int &$calls)
        {
        }

        public function fetch(): array
        {
            if ($this->calls !== null) {
                $this->calls++;
            }
            throw new ClientException($this->message);
        }
    };
}

/** @param array<string, mixed> $case */
function dispatch(array $case): mixed
{
    $countries = new Countries();
    $validator = new Validator();

    return match ($case['fn']) {
        'countries.all' => (function () use ($countries): array {
            $entries = [];
            foreach ($countries as $code => $name) {
                $entries[] = ['code' => $code, 'name' => $name];
            }
            return ['count' => count($entries), 'entries' => $entries];
        })(),

        'countries.eu_codes' => $countries->getCountryCodesInEU(),

        'countries.has_code' => $countries->hasCountryCode((string) $case['code']),

        'countries.get_name' => (function () use ($countries, $case): array {
            try {
                return ['ok' => true, 'value' => $countries[(string) $case['code']]];
            } catch (VatException $e) {
                return ['ok' => false, 'error_class' => $e::class, 'message' => $e->getMessage()];
            }
        })(),

        'countries.is_eu' => $countries->isCountryCodeInEU((string) $case['code']),

        'countries.offset_set' => (function () use ($countries, $case): array {
            try {
                $countries[(string) $case['code']] = (string) $case['name'];
                return ['ok' => true];
            } catch (VatException $e) {
                return ['ok' => false, 'error_class' => $e::class, 'message' => $e->getMessage()];
            }
        })(),

        'countries.offset_unset' => (function () use ($countries, $case): array {
            try {
                unset($countries[(string) $case['code']]);
                return ['ok' => true];
            } catch (VatException $e) {
                return ['ok' => false, 'error_class' => $e::class, 'message' => $e->getMessage()];
            }
        })(),

        'validator.vat_format' => $validator->validateVatNumberFormat((string) $case['vat']),

        'validator.vat_existence' => (function () use ($case): array {
            $called = false;
            $seenCountry = null;
            $seenNumber = null;
            $mode = (string) $case['vies_result'];
            $client = new class ($mode, $called, $seenCountry, $seenNumber) extends ViesClient {
                public function __construct(
                    private string $mode,
                    private bool &$called,
                    private ?string &$seenCountry,
                    private ?string &$seenNumber,
                ) {
                    parent::__construct();
                }

                public function checkVat(string $countryCode, string $vatNumber): bool
                {
                    $this->called = true;
                    $this->seenCountry = $countryCode;
                    $this->seenNumber = $vatNumber;
                    return match ($this->mode) {
                        'valid' => true,
                        'invalid' => false,
                        'unavailable' => throw new ViesServiceUnavailableException('MS_UNAVAILABLE'),
                        'fault' => throw new ViesException('INVALID_INPUT'),
                        default => throw new InvalidArgumentException("unknown vies_result {$this->mode}"),
                    };
                }
            };

            $v = new Validator($client);
            try {
                $res = $v->validateVatNumber((string) $case['vat']);
                return [
                    'ok' => true,
                    'value' => $res,
                    'vies_called' => $called,
                    'seen_country' => $seenCountry,
                    'seen_number' => $seenNumber,
                ];
            } catch (ViesException $e) {
                return [
                    'ok' => false,
                    'error_class' => $e::class,
                    'is_unavailable' => $e instanceof ViesServiceUnavailableException,
                    'message' => $e->getMessage(),
                    'vies_called' => $called,
                    'seen_country' => $seenCountry,
                    'seen_number' => $seenNumber,
                ];
            }
        })(),

        'validator.country_code' => $validator->validateCountryCode((string) $case['code']),

        'validator.ip_address' => $validator->validateIpAddress((string) $case['ip']),

        'vies.is_transient' => ViesServiceUnavailableException::isTransientFault((string) $case['fault']),

        'vies.check_vat' => (function () use ($case): array {
            $response = (object) $case['response'];
            $client = new class ($response) extends ViesClient {
                public function __construct(private object $response)
                {
                    parent::__construct();
                }

                public function getInfo(string $countryCode, string $vatNumber): object
                {
                    return $this->response;
                }
            };

            try {
                return ['ok' => true, 'value' => $client->checkVat((string) $case['country'], (string) $case['number'])];
            } catch (ViesException $e) {
                return ['ok' => false, 'error_class' => $e::class, 'message' => $e->getMessage()];
            }
        })(),

        'vies.get_info' => (function () use ($case): array {
            $response = (object) $case['response'];
            $client = new class ($response) extends ViesClient {
                public function __construct(private object $response)
                {
                    parent::__construct();
                }

                public function getInfo(string $countryCode, string $vatNumber): object
                {
                    return $this->response;
                }
            };

            $info = $client->getInfo((string) $case['country'], (string) $case['number']);
            return (array) $info;
        })(),

        'rates.constant_standard' => Rates::RATE_STANDARD,

        'rates.on_date' => (function () use ($case): array {
            $calls = 0;
            $rates = new Rates('', 3600, makeStaticRatesClient(sampleRatesDataset(), $calls));
            try {
                $value = $rates->getRateForCountryOnDate(
                    (string) $case['country'],
                    new DateTimeImmutable((string) $case['date']),
                    (string) $case['level']
                );
                return ['ok' => true, 'value' => $value];
            } catch (Throwable $e) {
                return ['ok' => false, 'error_class' => $e::class, 'message' => $e->getMessage()];
            }
        })(),

        'rates.unsorted_periods' => (function () use ($case): array {
            $dataset = [
                'NL' => [
                    new Period(new DateTimeImmutable('2010-01-01T00:00:00+00:00'), ['standard' => 19.0]),
                    new Period(new DateTimeImmutable('2020-01-01T00:00:00+00:00'), ['standard' => 21.0]),
                    new Period(new DateTimeImmutable('2015-01-01T00:00:00+00:00'), ['standard' => 20.5]),
                ],
            ];
            $calls = 0;
            $rates = new Rates('', 3600, makeStaticRatesClient($dataset, $calls));
            $results = [];
            foreach ($case['dates'] as $d) {
                $results[] = $rates->getRateForCountryOnDate((string) $case['country'], new DateTimeImmutable((string) $d));
            }
            return $results;
        })(),

        'rates.cache_roundtrip' => (function (): array {
            $tmpDir = sys_get_temp_dir() . '/ibericode-vat-conformance-' . getmypid();
            @mkdir($tmpDir, 0o700, true);
            $path = $tmpDir . '/rates.json';
            @unlink($path);
            try {
                $calls1 = 0;
                $r1 = new Rates($path, 3600, makeStaticRatesClient(sampleRatesDataset(), $calls1));
                $first = $r1->getRateForCountryOnDate('NL', new DateTimeImmutable('2025-01-01T00:00:00+00:00'));

                $calls2 = 0;
                $r2 = new Rates($path, 3600, makeStaticRatesClient(sampleRatesDataset(), $calls2));
                $second = $r2->getRateForCountryOnDate('NL', new DateTimeImmutable('2025-01-01T00:00:00+00:00'), 'reduced');

                $leftoverTmp = glob($path . '.*.tmp') ?: [];
                $cachedJson = json_decode((string) file_get_contents($path), true, flags: JSON_THROW_ON_ERROR);
                return [
                    'first_standard' => $first,
                    'second_reduced' => $second,
                    'first_fetch_calls' => $calls1,
                    'second_fetch_calls' => $calls2,
                    'leftover_tmp_count' => count($leftoverTmp),
                    'cached_has_nl' => isset($cachedJson['NL']),
                ];
            } finally {
                @unlink($path);
                @rmdir($tmpDir);
            }
        })(),

        'rates.cache_unreadable' => (function () use ($case): array {
            $tmpDir = sys_get_temp_dir() . '/ibericode-vat-conformance-' . getmypid();
            @mkdir($tmpDir, 0o700, true);
            $path = $tmpDir . '/unreadable.json';
            file_put_contents($path, (string) $case['contents']);
            try {
                $calls = 0;
                $r = new Rates($path, 3600, makeStaticRatesClient(sampleRatesDataset(), $calls));
                $rate = $r->getRateForCountryOnDate('NL', new DateTimeImmutable('2025-01-01T00:00:00+00:00'));
                $rewritten = json_decode((string) file_get_contents($path), true);
                return [
                    'rate' => $rate,
                    'fetch_calls' => $calls,
                    'rewritten_is_valid_json' => is_array($rewritten) && isset($rewritten['NL']),
                ];
            } finally {
                @unlink($path);
                @rmdir($tmpDir);
            }
        })(),

        'rates.cache_stale_fallback' => (function (): array {
            $tmpDir = sys_get_temp_dir() . '/ibericode-vat-conformance-' . getmypid();
            @mkdir($tmpDir, 0o700, true);
            $path = $tmpDir . '/stale.json';
            @unlink($path);
            try {
                $calls1 = 0;
                $r1 = new Rates($path, 3600, makeStaticRatesClient(sampleRatesDataset(), $calls1));
                $r1->getRateForCountryOnDate('NL', new DateTimeImmutable('2025-01-01T00:00:00+00:00'));

                $calls2 = 0;
                $r2 = new Rates($path, -1, makeFailingRatesClient('Service is down', $calls2));
                $fallbackRate = $r2->getRateForCountryOnDate('NL', new DateTimeImmutable('2025-01-01T00:00:00+00:00'));
                return [
                    'ok' => true,
                    'value' => $fallbackRate,
                    'remote_attempts' => $calls2,
                ];
            } finally {
                @unlink($path);
                @rmdir($tmpDir);
            }
        })(),

        'rates.cache_missing_client_error' => (function (): array {
            $tmpDir = sys_get_temp_dir() . '/ibericode-vat-conformance-' . getmypid();
            @mkdir($tmpDir, 0o700, true);
            $path = $tmpDir . '/missing.json';
            file_put_contents($path, 'foobar');
            try {
                $calls = 0;
                $r = new Rates($path, 3600, makeFailingRatesClient('Service is down', $calls));
                $r->getRateForCountryOnDate('NL', new DateTimeImmutable('2025-01-01T00:00:00+00:00'));
                return ['ok' => true];
            } catch (ClientException $e) {
                return ['ok' => false, 'error_class' => $e::class, 'message' => $e->getMessage()];
            } finally {
                @unlink($path);
                @rmdir($tmpDir);
            }
        })(),

        'rates.client_parse' => (function () use ($case): array {
            $client = new IbericodeVatRatesClient();
            $method = new ReflectionMethod($client, 'parseResponse');
            try {
                /** @var array<string, list<Period>> $parsed */
                $parsed = $method->invoke($client, (string) $case['body']);
                $out = [];
                foreach ($parsed as $country => $periods) {
                    foreach ($periods as $p) {
                        $out[$country][] = [
                            'effective_from' => $p->getEffectiveFrom()->format(DateTimeInterface::ATOM),
                            'rates' => $p->getRates(),
                        ];
                    }
                }
                return ['ok' => true, 'data' => $out];
            } catch (Throwable $e) {
                return ['ok' => false, 'error_class' => $e::class, 'message' => $e->getMessage()];
            }
        })(),

        'geolocation.construct' => (function () use ($case): array {
            try {
                if ($case['service'] === null) {
                    new Geolocator();
                } else {
                    new Geolocator((string) $case['service']);
                }
                return ['ok' => true];
            } catch (Throwable $e) {
                return ['ok' => false, 'error_class' => $e::class, 'message' => $e->getMessage()];
            }
        })(),

        'geolocation.empty_ip' => (function () use ($case): string {
            $geo = new Geolocator((string) $case['service']);
            return $geo->locateIpAddress('');
        })(),

        default => throw new InvalidArgumentException("unknown fn {$case['fn']}"),
    };
}
