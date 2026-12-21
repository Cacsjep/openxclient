# Builds the sub services (services\) into services\<name>\dist\, from where a debug build of openxclient.exe starts them and
# installer\Package.wxs takes them. Needs the .NET SDK. Used by developers, installer\build.ps1, ci.yml and release.yml.
#
# The version is that of Cargo.toml (a sub service has none of its own). Only the files of files.txt are copied; then the program
# is started from there: "hello" must answer with the version, and a login at an address where nobody answers must fail
# without a file being missed. So a library missing in files.txt is found here, not at a customer.
#
# -Restore writes the lock file anew: only after a package was changed on purpose.
# -Audit builds nothing: it asks nuget.org for known holes in the packages and fails when the library of one is shipped.
param([switch]$Restore, [switch]$Audit)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$version = (Select-String -Path "$root\Cargo.toml" -Pattern '^version\s*=\s*"(.+)"').Matches[0].Groups[1].Value
$name = 'openxclient-mip'
$from = "$root\services\mip"
$dist = "$from\dist"
Push-Location $from
try {
    if ($Restore) { dotnet restore --force-evaluate } else { dotnet restore --locked-mode }
    if ($LASTEXITCODE -ne 0) { throw 'The packages could not be restored as the lock file has them.' }
    $files = @(Get-Content files.txt | Where-Object { $_ -and -not $_.StartsWith('#') })
    if ($Audit) {
        $found = (dotnet list package --vulnerable --include-transitive --format json | Out-String | ConvertFrom-Json).projects.frameworks
        if ($LASTEXITCODE -ne 0) { throw 'The packages could not be checked.' }
        $bad = @(@($found.topLevelPackages) + @($found.transitivePackages) | Where-Object { $_ })
        # Milestone's packages are not named like their files.
        $ships = { param($id) $files -contains "$id.dll" -or $id -like 'MilestoneSystems.*' }
        foreach ($b in $bad) { Write-Host ('{0} {1}: {2} {3}' -f $b.id, $b.resolvedVersion, ($b.vulnerabilities.advisoryurl -join ' '), $(if (& $ships $b.id) { 'SHIPPED' } else { 'not shipped' })) }
        if ($bad | Where-Object { & $ships $_.id }) { throw 'A library that is shipped has a known hole.' }
        Write-Host 'No library that is shipped has a known hole.'
        return
    }
    $busy = @(Get-Process $name -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dist\*" })
    if ($busy) { throw "A debug build of openxclient.exe uses $dist now (process $($busy.Id -join ', ')): stop it first." }
    dotnet build --no-restore -c Release -nologo -v quiet "-p:Version=$version"
    if ($LASTEXITCODE -ne 0) { throw "$name did not build." }
    if (Test-Path $dist) { Remove-Item $dist -Recurse -Force }
    New-Item -ItemType Directory $dist | Out-Null
    foreach ($file in $files) {
        Copy-Item "bin\Release\net472\$file" $dist
    }

    # Started as openxclient.exe does it: a line in, a line out.
    $start = New-Object Diagnostics.ProcessStartInfo "$dist\$name.exe"
    $start.UseShellExecute = $false; $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $true; $start.RedirectStandardOutput = $true
    $p = [Diagnostics.Process]::Start($start)
    $p.StandardInput.WriteLine('{"jsonrpc":"2.0","id":1,"method":"hello"}')
    $p.StandardInput.WriteLine('{"jsonrpc":"2.0","id":2,"method":"connect","params":{"server":"https://127.0.0.1:9/","token":"e30.e30.e30"}}')
    $p.StandardInput.Close()
    $said = $p.StandardOutput.ReadToEndAsync()
    if (-not $p.WaitForExit(60000)) { $p.Kill(); throw "$name did not end within a minute." }
    $lines = @($said.Result -split "`n" | Where-Object { $_ } | ForEach-Object { $_ | ConvertFrom-Json })
    $hello = $lines | Where-Object { $_.id -eq 1 }
    $login = $lines | Where-Object { $_.id -eq 2 }
    if ($hello.result.version -ne $version) { throw "$name says it is version '$($hello.result.version)', not $version." }
    if (-not $login.error -or $login.error.message -match 'FileNotFound|FileLoad|TypeLoad|DependencyResolution' -or ($lines | Where-Object { $_.method -eq 'log' })) { throw "A file is missing in files.txt: $($said.Result)" }
    $all = Get-ChildItem $dist
    Write-Host ('Built {0} {1}: {2} files, {3:N1} MB in {4}' -f $name, $version, $all.Count, (($all | Measure-Object Length -Sum).Sum / 1MB), $dist)
} finally {
    Pop-Location
}
