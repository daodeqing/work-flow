$env:RUSTUP_HOME = "D:\tools\work platform\rustup"
$env:CARGO_HOME = "D:\tools\work platform\cargo"
$env:PLAYWRIGHT_BROWSERS_PATH = "D:\tools\work platform\ms-playwright"

$cargoBin = Join-Path $env:CARGO_HOME "bin"
$pathEntries = @($env:PATH -split ';' | Where-Object { $_ -ne '' })
if (-not ($pathEntries -contains $cargoBin)) {
    $env:PATH = "$cargoBin;$env:PATH"
}

if (-not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path $vswhere) {
        $vsPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        if ($vsPath) {
            $vcvars = Join-Path $vsPath "VC\Auxiliary\Build\vcvars64.bat"
            if (Test-Path $vcvars) {
                $envDump = & cmd.exe /c "`"$vcvars`" >nul && set"
                foreach ($line in $envDump) {
                    $idx = $line.IndexOf('=')
                    if ($idx -gt 0) {
                        $name = $line.Substring(0, $idx)
                        $val = $line.Substring($idx + 1)
                        switch -Exact ($name.ToUpperInvariant()) {
                            "PATH"    { $env:PATH = $val }
                            "INCLUDE" { $env:INCLUDE = $val }
                            "LIB"     { $env:LIB = $val }
                            "LIBPATH" { $env:LIBPATH = $val }
                        }
                    }
                }
                $pathEntries = @($env:PATH -split ';' | Where-Object { $_ -ne '' })
                if (-not ($pathEntries -contains $cargoBin)) {
                    $env:PATH = "$cargoBin;$env:PATH"
                }
            }
        }
    }
}
