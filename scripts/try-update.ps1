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
(Get-Content $feed) -replace 'https://github.com/.*/', 'http://localhost:8099/' | Set-Content $feed
$server = Start-Process python -ArgumentList '-m', 'http.server', '8099', '--bind', 'localhost', '--directory', $site -PassThru -WindowStyle Hidden

function Look($name) {
  $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $picture = [System.Drawing.Bitmap]::new($screen.Width, $screen.Height)
  [System.Drawing.Graphics]::FromImage($picture).CopyFromScreen(0, 0, 0, 0, $picture.Size)
  $picture.Save("$root\dist\look\$name.png")
}

# Opens the app and accepts what the updater offers, until $done or for a minute.
function Update($name, [scriptblock]$done) {
  Remove-Item -Recurse HKCU:\Software\johnny4young -ErrorAction SilentlyContinue
  Set-Content $known 'http://localhost:8099/appcast-windows.xml', (Half "$work\public")
  $script:app = Start-Process "$folder\Atalaya.exe" -PassThru
  $of = [System.Windows.Automation.AutomationElement]
  $mine = [System.Windows.Automation.PropertyCondition]::new($of::ProcessIdProperty, $app.Id)
  $button = [System.Windows.Automation.PropertyCondition]::new($of::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
  $pressed = 0
  foreach ($second in 1..60) {
    Start-Sleep 1
    if (& $done) { break }
    foreach ($window in $of::RootElement.FindAll('Children', $mine)) {
      foreach ($found in $window.FindAll('Descendants', $button)) {
        if ($found.Current.Name -match '^Install' -and $found.Current.IsEnabled) {
          Look "$name-$pressed"
          $found.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
          $pressed++
        }
      }
    }
  }
  Look "$name-end"
  $pressed
}
$replaced = { (Get-Content $known -Raw) -eq $original }

try {
  Copy-Item $setup "$work\good.exe"
  Add-Content $setup 'changed'
  $script:until = (Get-Date).AddSeconds(25)
  $pressed = Update 'refused' { (Get-Date) -gt $script:until }
  if (-not $pressed) { throw 'it offered nothing' }
  if ($app.HasExited -or (& $replaced)) { throw 'it installed what nobody signed' }
  $app.Kill()
  $app.WaitForExit()
  'refused the one with another signature'

  Copy-Item "$work\good.exe" $setup -Force
  Update 'updated' $replaced | Out-Null
  if (-not (& $replaced)) { throw 'it did not install the new one' }
  Start-Sleep 10
  $back = Get-Process Atalaya -ErrorAction SilentlyContinue
  Look 'back'
  if (-not $back -or $back.Id -contains $app.Id) { throw 'it did not come back' }
  'updated itself'
} finally {
  Stop-Process -Name Atalaya -Force -ErrorAction SilentlyContinue
  Stop-Process $server -Force -ErrorAction SilentlyContinue
}
