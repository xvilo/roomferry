<#
Packages RoomFerry for Windows in two steps, so the exe can be signed in between:
  package.ps1 stage      build the exe and collect the files in dist\stage
  package.ps1 installer  turn dist\stage into dist\release\RoomFerry-<version>-setup.exe
Set CARGO_TARGET_DIR to a short path if linking fails with LNK1104.
#>
param([Parameter(Mandatory)][ValidateSet('stage', 'installer')][string]$Step)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$InnoVersion = '7.1.1'
$InnoHash = '116cc1548c861f2f9bb9aef9b3017ed834e49804b6435853a8b6ba2e8f76ba67'

$root = (Resolve-Path "$PSScriptRoot\..\..").Path
$stage = "$root\dist\stage"
$release = "$root\dist\release"

function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE" }
}

Push-Location $root
try {
    if ($Step -eq 'stage') {
        Invoke-Checked cargo @('build', '--release', '--locked', '-p', 'roomferry')
        if (Test-Path $stage) { Remove-Item -Recurse $stage }
        New-Item -ItemType Directory -Force $stage | Out-Null
        Invoke-Checked cargo @('about', 'generate', '--locked', '-m', 'crates\app\Cargo.toml', '-c', 'about.toml', '-o', "$stage\THIRD-PARTY-LICENSES.html", 'about.hbs')
        $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }
        Copy-Item "$target\release\roomferry.exe" $stage
        Copy-Item "$root\LICENSE" "$stage\LICENSE.txt"
    }
    else {
        $version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
        $inno = Join-Path ([IO.Path]::GetTempPath()) "roomferry-inno-$InnoVersion"
        if (-not (Test-Path "$inno\tools\ISCC.exe")) {
            $zip = "$inno.zip"
            Invoke-WebRequest -UseBasicParsing "https://api.nuget.org/v3-flatcontainer/tools.innosetup/$InnoVersion/tools.innosetup.$InnoVersion.nupkg" -OutFile $zip
            if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $InnoHash) { throw 'Inno Setup download has the wrong checksum' }
            Expand-Archive -Force $zip $inno
            Remove-Item $zip
        }
        if (Test-Path $release) { Remove-Item -Recurse $release }
        Invoke-Checked "$inno\tools\ISCC.exe" @('/Qp', "/DVersion=$version", "/DStage=$stage", "/DOutput=$release", "$PSScriptRoot\roomferry.iss")
        Get-ChildItem $release | ForEach-Object { "$($_.Name)  $([math]::Round($_.Length / 1MB, 1)) MB" }
    }
}
finally { Pop-Location }
