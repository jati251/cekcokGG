$ErrorActionPreference = 'Stop'
$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$envFile = Join-Path $repo '.env.lang.local'

if (-not (Test-Path -LiteralPath $envFile -PathType Leaf)) {
    throw "Missing .env.lang.local (gitignored). Create it with MINIO_ENDPOINT, MINIO_BUCKET, MINIO_ACCESS_KEY, MINIO_SECRET_KEY."
}

Get-Content -LiteralPath $envFile | ForEach-Object {
    if ($_ -match '^\s*([^#=]+?)\s*=\s*(.+?)\s*$') {
        [Environment]::SetEnvironmentVariable($Matches[1], $Matches[2], 'Process')
    }
}

Push-Location -LiteralPath $repo
try {
    Write-Host "[1/2] Packing & encrypting lang/id-ID -> lang/id-ID.lpack..." -ForegroundColor Cyan
    cargo run --release -p larp-game --bin pack_lang
    if ($LASTEXITCODE -ne 0) { throw "pack_lang failed ($LASTEXITCODE)" }

    Write-Host "[2/2] Uploading lang/id-ID.lpack to MinIO ($env:MINIO_ENDPOINT/$env:MINIO_BUCKET)..." -ForegroundColor Cyan
    python -c "
import os, hashlib, hmac, datetime, urllib.request, ssl

endpoint = os.environ['MINIO_ENDPOINT'].rstrip('/')
bucket = os.environ['MINIO_BUCKET']
access = os.environ['MINIO_ACCESS_KEY']
secret = os.environ['MINIO_SECRET_KEY']
region = 'us-east-1'
path = f'/{bucket}/id-ID.lpack'
data = open(r'lang\id-ID.lpack', 'rb').read()

def sign(key, msg):
    return hmac.new(key, msg.encode('utf-8'), hashlib.sha256).digest()

t = datetime.datetime.now(datetime.timezone.utc)
amz_date = t.strftime('%Y%m%dT%H%M%SZ')
date_stamp = t.strftime('%Y%m%d')
host = endpoint.split('://', 1)[1].split('/', 1)[0]
payload_hash = hashlib.sha256(data).hexdigest()

headers_map = {
    'content-type': 'application/octet-stream',
    'host': host,
    'x-amz-content-sha256': payload_hash,
    'x-amz-date': amz_date,
}
signed_headers = ';'.join(sorted(headers_map.keys()))
canonical_headers = ''.join(f'{k}:{headers_map[k]}\n' for k in sorted(headers_map.keys()))
canonical_req = f'PUT\n{path}\n\n{canonical_headers}\n{signed_headers}\n{payload_hash}'
scope = f'{date_stamp}/{region}/s3/aws4_request'
string_to_sign = f'AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n' + hashlib.sha256(canonical_req.encode()).hexdigest()

k_date = sign(('AWS4' + secret).encode('utf-8'), date_stamp)
k_region = sign(k_date, region)
k_service = sign(k_region, 's3')
signing_key = sign(k_service, 'aws4_request')
sig = hmac.new(signing_key, string_to_sign.encode('utf-8'), hashlib.sha256).hexdigest()

req = urllib.request.Request(endpoint + path, data=data, method='PUT')
req.add_header('content-type', 'application/octet-stream')
req.add_header('x-amz-content-sha256', payload_hash)
req.add_header('x-amz-date', amz_date)
req.add_header('Authorization', f'AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={signed_headers}, Signature={sig}')

ctx = ssl._create_unverified_context()
with urllib.request.urlopen(req, timeout=120, context=ctx) as resp:
    print(f'Upload OK: HTTP {resp.status} ({len(data)} bytes)')
"
    if ($LASTEXITCODE -ne 0) { throw "MinIO upload failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
}
