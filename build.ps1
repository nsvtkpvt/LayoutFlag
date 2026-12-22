$ErrorActionPreference='Stop'
Push-Location $PSScriptRoot
try {
    function Run-Cargo { & cargo @args; if($LASTEXITCODE){throw "cargo $args failed"} }
    Run-Cargo fmt --all '--' --check
    foreach($edition in 'LayoutFlag','LayoutFlag-Full','LayoutFlag-Flags','LayoutFlag-Words') {
    $features=switch ($edition){'LayoutFlag' {'gui'} 'LayoutFlag-Full' {'flags,words'} 'LayoutFlag-Flags' {'flags'} 'LayoutFlag-Words' {'words'}}
    $profile=if($edition -eq 'LayoutFlag'){'release'}else{'compact'}
    Run-Cargo clippy --locked --no-default-features --features $features --all-targets '--' -D warnings
    Run-Cargo test --locked --no-default-features --features $features
    $previous=$env:CARGO_ENCODED_RUSTFLAGS
    $cargoHome=if($env:CARGO_HOME){$env:CARGO_HOME}else{Join-Path $HOME '.cargo'}
    try {
        $env:CARGO_ENCODED_RUSTFLAGS=@('-C','target-feature=+crt-static',"--remap-path-prefix=$cargoHome=/cargo","--remap-path-prefix=$PSScriptRoot=/layoutflag","--remap-path-prefix=$HOME=/home") -join [char]31
        Run-Cargo build --locked --no-default-features --features $features --profile $profile
    } finally { $env:CARGO_ENCODED_RUSTFLAGS=$previous }
    $meta=cargo metadata --locked --no-default-features --features $features --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE) {throw 'Cannot read package metadata'}
    $version=($meta.packages | Where-Object name -eq 'layoutflag').version
    $tag='v'+($version -replace '^(\d+\.\d+)\.0$','$1')
    if($env:GITHUB_REF_TYPE -eq 'tag' -and $env:GITHUB_REF_NAME -cne $tag){throw "Expected tag $tag"}
    $dist=Join-Path $PSScriptRoot 'dist'
    if($edition -ne 'LayoutFlag'){$dist=Join-Path $dist $edition}
    New-Item -ItemType Directory -Force $dist | Out-Null
    Copy-Item "target\x86_64-pc-windows-msvc\$profile\LayoutFlag.exe" "$dist\$edition.exe" -Force
    if((Get-Item "$dist\$edition.exe").VersionInfo.ProductVersion -cne $tag.Substring(1)){throw 'Invalid EXE version'}
    Copy-Item 'LICENSE' $dist -Force
    $manual=if($edition -eq 'LayoutFlag'){'README.txt'}else{'CONSOLE.txt'}
    Copy-Item $manual "$dist\README.txt" -Force
    $notices=foreach($p in $meta.packages | Where-Object source | Sort-Object name,version){
        $files=Get-ChildItem (Split-Path $p.manifest_path) -File | Where-Object Name -Match '^(license|licence|copying|notice)'
        if(!$files){throw "Missing license: $($p.name)"}
        foreach($file in $files){"`n=== $($p.name) $($p.version) / $($file.Name) ===`n"; [IO.File]::ReadAllText($file.FullName)}
    }
    $notices | Set-Content "$dist\THIRD-PARTY.txt" -Encoding utf8
    # Package an explicit file list. The executable creates missing user data on first run.
    $zip="$edition-$tag-Win11-x64.zip"
    Compress-Archive -Path "$dist\$edition.exe","$dist\LICENSE","$dist\README.txt","$dist\THIRD-PARTY.txt" -DestinationPath $zip -Force
    "$((Get-FileHash $zip).Hash.ToLowerInvariant())  $zip" | Set-Content "$zip.sha256" -Encoding ascii
    Get-FileHash "$dist\$edition.exe"
    }
} finally { Pop-Location }
