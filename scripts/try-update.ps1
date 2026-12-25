# Checks on Windows that the installed Atalaya replaces itself with a newer version, and refuses
# one signed by someone else. The key, the address and the version are invented.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
$root = Split-Path $PSScriptRoot
$git = "$env:ProgramFiles\Git"
$openssl = "$git\usr\bin\openssl.exe"
$folder = "$env:LOCALAPPDATA\Programs\Atalaya"
$known = "$folder\updates.txt"
$original = Get-Content $known -Raw
$work = New-Item -ItemType Directory "$env:TEMP\atalaya-try-$PID"
$site = New-Item -ItemType Directory "$work\dist\release"
New-Item -ItemType Directory "$work\scripts", "$work\packaging", "$root\dist\look" -Force | Out-Null
$env:ATALAYA_HOME = "$work\home"
$env:RUST_BACKTRACE = '1'

function Half($file) {
  $bytes = [IO.File]::ReadAllBytes($file)
  [Convert]::ToBase64String($bytes[($bytes.Length - 32)..($bytes.Length - 1)])
}
& $openssl genpkey -algorithm ed25519 -outform DER -out "$work\private"
& $openssl pkey -inform DER -in "$work\private" -pubout -outform DER -out "$work\public"
$env:UPDATE_KEY = Half "$work\private"
Set-Content "$work\packaging\update-key.txt" (Half "$work\public")

# The same installer under another version, announced by the script of a release.
$setup = "$site\Atalaya-99.0.0-windows-x86_64-setup.exe"
Copy-Item (Get-Item "$root\dist\release\*-setup.exe") $setup
Set-Content "$site\Atalaya-99.0.0-macos.dmg" none
(Get-Content "$root\Cargo.toml") -replace '^version = .*', 'version = "99.0.0"' | Set-Content "$work\Cargo.toml"
Copy-Item "$root\scripts\feed.sh" "$work\scripts\"
& "$git\bin\bash.exe" "$($work.FullName.Replace('\', '/'))/scripts/feed.sh"
if ($LASTEXITCODE) { throw 'no feed' }
$feed = "$site\appcast-windows.xml"
$at = '127.0.0.1:8099'
(Get-Content $feed) -replace 'https://github.com/.*/', "http://$at/" | Set-Content $feed
$server = Start-Process python -ArgumentList '-m', 'http.server', '8099', '--bind', '127.0.0.1', '--directory', $site -PassThru -WindowStyle Hidden -RedirectStandardError "$work\asked"
# The updater asks as soon as it opens, and until the next day it does not ask again.
foreach ($second in 1..30) {
  try { $answer = Invoke-WebRequest "http://$at/appcast-windows.xml" -UseBasicParsing; break } catch { Start-Sleep 1 }
}
if (-not $answer) { throw 'the test server did not start' }
Add-Type -Namespace Win -Name User -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr w, IntPtr l);'

function Look($name) {
  $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $picture = [System.Drawing.Bitmap]::new($screen.Width, $screen.Height)
  [System.Drawing.Graphics]::FromImage($picture).CopyFromScreen(0, 0, 0, 0, $picture.Size)
  $picture.Save("$root\dist\look\$name.png")
}

# Opens the app and accepts what the updater offers, until $done or for two minutes.
function Update($name, [scriptblock]$done) {
  Remove-Item -Recurse HKCU:\Software\johnny4young -ErrorAction SilentlyContinue
  Set-Content $known "http://${at}/appcast-windows.xml", (Half "$work\public")
  $script:app = Start-Process "$folder\Atalaya.exe" -PassThru -RedirectStandardError "$work\said"
  # Without asking for it now, there is no exit code later.
  $null = $app.Handle
  $of = [System.Windows.Automation.AutomationElement]
  $mine = [System.Windows.Automation.PropertyCondition]::new($of::ProcessIdProperty, $app.Id)
  $script:pressed = $null
  $end = (Get-Date).AddMinutes(2)
  while ((Get-Date) -lt $end) {
    Start-Sleep 1
    if (& $done) { break }
    try {
      foreach ($window in $of::RootElement.FindAll('Children', $mine)) {
        foreach ($found in $window.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition)) {
          if ($found.Current.Name -match '^Install' -and $found.Current.IsEnabled) {
            Look "$name-offer"
            # BM_CLICK: automation sees these buttons as plain panes, with nothing to invoke.
            [Win.User]::PostMessage([IntPtr]$found.Current.NativeWindowHandle, 0xF5, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
            $script:pressed = Get-Date
          }
        }
      }
    } catch [System.Windows.Automation.ElementNotAvailableException] {
      # It closed while it was being read.
    }
  }
  Look "$name-end"
}
$replaced = { (Get-Content $known -Raw -ErrorAction SilentlyContinue) -eq $original }

try {
  Copy-Item $setup "$work\good.exe"
  Add-Content $setup 'changed'
  # Enough after accepting it to download, verify and install.
  Update 'refused' { $pressed -and ((Get-Date) - $pressed).TotalSeconds -gt 20 }
  if (-not $pressed) { throw 'it offered nothing' }
  if ($app.HasExited -or (& $replaced)) { throw 'it installed what nobody signed' }
  $app.Kill()
  $app.WaitForExit()
  'refused the one with another signature'

  Copy-Item "$work\good.exe" $setup -Force
  Update 'updated' $replaced
  if (-not (& $replaced)) { throw 'it did not install the new one' }
  if (-not $app.HasExited -or $app.ExitCode) { throw 'it did not end well' }
  Start-Sleep 10
  $back = Get-Process Atalaya -ErrorAction SilentlyContinue
  Look 'back'
  if (-not $back -or $back.Id -contains $app.Id) { throw 'it did not come back' }
  'updated itself'
} catch {
  # What each side knew.
  Get-Content "$work\asked", "$env:ATALAYA_HOME\atalaya.log", $feed -ErrorAction SilentlyContinue
  Get-ItemProperty HKCU:\Software\johnny4young\Atalaya\WinSparkle -ErrorAction SilentlyContinue
  # How it ended. One thread left is a process already ending; a crash also says why.
  "exited: $($app.HasExited), code: $(if ($app.HasExited) { '0x{0:X}' -f $app.ExitCode })"
  Get-Content "$work\said" -ErrorAction SilentlyContinue
  Get-Process Atalaya -ErrorAction SilentlyContinue | ForEach-Object {
    "process $($_.Id), window: $($_.MainWindowHandle)"
    $_.Threads | ForEach-Object { "  thread $($_.Id): $($_.ThreadState) $($_.WaitReason)" }
  }
  Get-CimInstance Win32_Process | Where-Object Name -match 'atalaya|setup|werfault|jitdebugger' | ForEach-Object { "$($_.ProcessId) of $($_.ParentProcessId): $($_.CommandLine)" }
  Get-WinEvent -FilterHashtable @{ LogName = 'Application'; Id = 1000, 1001, 1002 } -MaxEvents 5 -ErrorAction SilentlyContinue | ForEach-Object { "$($_.TimeCreated) $($_.Message)" }
  throw
} finally {
  Stop-Process -Name Atalaya -Force -ErrorAction SilentlyContinue
  Stop-Process $server -Force -ErrorAction SilentlyContinue
}
