$ErrorActionPreference = 'Stop'
$failed = $false
$installer = $env:FEEDLESS_UPDATE_INSTALLER
$installDir = $env:FEEDLESS_UPDATE_INSTALL_DIR
$stagingDir = $env:FEEDLESS_UPDATE_STAGING_DIR

function ConvertTo-QuotedArgument([string]$Value) {
  $escaped = $Value -replace '(\\*)"', '$1$1\"'
  $escaped = $escaped -replace '(\\+)$', '$1$1'
  return '"' + $escaped + '"'
}

try {
  $waitPid = [int]$env:FEEDLESS_UPDATE_WAIT_PID
  $deadline = [DateTime]::UtcNow.AddSeconds(60)
  while ($null -ne (Get-Process -Id $waitPid -ErrorAction SilentlyContinue)) {
    if ([DateTime]::UtcNow -ge $deadline) {
      throw 'timeout'
    }
    Start-Sleep -Milliseconds 200
  }

  $installerArgs = (
    '/SILENT /NORESTART /CLOSEAPPLICATIONS /NORESTARTAPPLICATIONS /FeedlessUpdate=1 /DIR=' +
    (ConvertTo-QuotedArgument $installDir)
  )
  $process = Start-Process -FilePath $installer -ArgumentList $installerArgs -Wait -PassThru
  if ($process.ExitCode -ne 0) {
    throw 'installer'
  }

  $app = Join-Path $installDir 'feedless-yt.exe'
  if (-not (Test-Path -LiteralPath $app -PathType Leaf)) {
    throw 'missing-app'
  }
  Start-Process -FilePath $app -WorkingDirectory $installDir | Out-Null
} catch {
  $failed = $true
} finally {
  if ($stagingDir -and (Test-Path -LiteralPath $stagingDir)) {
    for ($attempt = 0; $attempt -lt 5; $attempt++) {
      try {
        Remove-Item -LiteralPath $stagingDir -Recurse -Force -ErrorAction Stop
        break
      } catch {
        Start-Sleep -Milliseconds 200
      }
    }
  }
}

if ($failed) {
  try {
    $shell = New-Object -ComObject WScript.Shell
    $null = $shell.Popup(
      'Feedless could not complete the update. The current installation was not uninstalled; you can try again later.',
      0,
      'Feedless',
      4112
    )
  } catch {
  }
  exit 1
}
