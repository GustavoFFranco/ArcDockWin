param([switch]$Testar, [switch]$Instalar, [switch]$Desinstalar, [switch]$Restaurar)
# Ícones Tahoe: aplica os ícones do MacTahoe em atalhos, pastas, discos, Lixeira e Este Computador.
# Fica na bandeja; reaplica de X em X horas (pega apps novos e atalhos recriados por atualizações).

$Base       = $PSScriptRoot
$Apps       = Join-Path $Base 'apps'
$Sis        = Join-Path $Base 'sistema'
$BackupFile = Join-Path $Base 'backup.json'
$ConfigFile = Join-Path $Base 'config.json'
$TaskName   = 'Icones Tahoe'
$DockPinned = "$env:APPDATA\ArcDockWin\pinned.txt"
$DockIcons  = "$env:APPDATA\ArcDockWin\icons.txt"
$UseZhTw    = [Globalization.CultureInfo]::CurrentUICulture.TwoLetterISOLanguageName -eq 'zh'
$UiText = @{
  'Ícones Tahoe' = 'Tahoe 圖示'
  'Aplicar agora' = '立即套用'
  'Aplicar automaticamente' = '自動套用'
  'Desligado' = '關閉'
  'A cada 1 hora' = '每 1 小時'
  'Restaurar ícones do Windows' = '還原 Windows 圖示'
  'Sair' = '結束'
  'aplicando...' = '正在套用…'
  'atalho(s) trocado(s)' = '個捷徑已更新'
  'com erro' = '個失敗'
  'Ícones originais do Windows restaurados' = '已還原 Windows 原始圖示'
}
function Get-UiText([string]$Text) {
  if ($UseZhTw -and $UiText.ContainsKey($Text)) { return $UiText[$Text] }
  return $Text
}

# Executáveis do Windows cujo nome não bate com os nomes do tema (que é de Linux)
$Extra = @{
  msedge = 'microsoft-edge'; chrome = 'google-chrome'; code = 'visual-studio-code'
  cmd = 'terminal'; powershell = 'terminal'; powershell_ise = 'terminal'; pwsh = 'terminal'; wt = 'terminal'; windowsterminal = 'terminal'
  wsl = 'terminal'; 'git-bash' = 'terminal'; 'git-cmd' = 'terminal'; 'git-gui' = 'git'
  explorer = 'file-manager'; taskmgr = 'utilities-system-monitor'; perfmon = 'utilities-system-monitor'
  control = 'preferences-system'; pythonw = 'python'; robloxplayerbeta = 'roblox'; robloxstudiobeta = 'roblox'
  notepad = 'accessories-text-editor'; charmap = 'accessories-character-map'
  mstsc = 'remote-desktop'; cleanmgr = 'accessories-system-cleaner'; dfrgui = 'gnome-disks'
  zapfast = 'whatsapp'; 'whatsapp.root' = 'whatsapp'; osk = 'preferences-desktop-keyboard'; msconfig = 'preferences-system'; msinfo32 = 'preferences-system'
  firefox = 'firefox'; outlook = 'ms-outlook'; winword = 'ms-word'; excel = 'ms-excel'
  powerpnt = 'ms-powerpoint'; onenote = 'ms-onenote'; discord = 'discord'; obsidian = 'obsidian'
}

# CLSIDs de pastas conhecidas: o Explorer mostra ícones distintos para cada localização.
$ExplorerFolders = @(
  @{ Id = '{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}'; Icon = 'user-desktop' },
  @{ Id = '{d3162b92-9365-467a-956b-92703aca08af}'; Icon = 'folder-documents' },
  @{ Id = '{374DE290-123F-4565-9164-39C4925E467B}'; Icon = 'folder-download' },
  @{ Id = '{24ad3ad4-a569-4530-98e1-ab02f9417aa8}'; Icon = 'folder-images' },
  @{ Id = '{3dfdf296-dbec-4fb4-81d1-6a3438bcf4de}'; Icon = 'folder-music' },
  @{ Id = '{f86fa3ab-70d2-4fc7-9c99-fcbf05467f3a}'; Icon = 'folder-videos' },
  # Barra lateral: Início, Galeria e Rede
  @{ Id = '{f874310e-b6b7-47dc-bc84-b9e6b38f5903}'; Icon = 'user-home' },
  @{ Id = '{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}'; Icon = 'shotwell'; Dir = 'apps' },
  @{ Id = '{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}'; Icon = 'network-workgroup'; Dir = 'apps' }
)

function Test-Admin { ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) }

# A tarefa executa este arquivo no próximo logon. Recusa caminhos que outra conta
# possa alterar, inclusive diretórios ancestrais e pontos de redirecionamento.
function Test-TrustedScriptPath([string]$Path) {
  $trusted = @(
    [Security.Principal.WindowsIdentity]::GetCurrent().User.Value,
    'S-1-5-18',       # LocalSystem
    'S-1-5-32-544',   # Administradores
    'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464' # TrustedInstaller
  )
  $replace = [Security.AccessControl.FileSystemRights]::Delete -bor
           [Security.AccessControl.FileSystemRights]::DeleteSubdirectoriesAndFiles -bor
           [Security.AccessControl.FileSystemRights]::ChangePermissions -bor
           [Security.AccessControl.FileSystemRights]::TakeOwnership
  try {
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction Stop
    while ($null -ne $item) {
      if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { return $false }
      $acl = Get-Acl -LiteralPath $item.FullName -ErrorAction Stop
      $sddl = $acl.GetSecurityDescriptorSddlForm([Security.AccessControl.AccessControlSections]::Access)
      if (-not $sddl.Contains('D:') -or $sddl.Contains('NO_ACCESS_CONTROL')) { return $false }
      $owner = $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value
      if ($owner -notin $trusted) { return $false }
      $write = $replace
      if ($item -is [IO.FileInfo]) { $write = $write -bor [Security.AccessControl.FileSystemRights]::Write }
      $rules = @($acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]))
      if ($rules.Count -eq 0) { return $false }
      foreach ($rule in $rules) {
        if ($rule.AccessControlType -eq [Security.AccessControl.AccessControlType]::Allow -and
            ($rule.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) -eq 0 -and
            ($rule.FileSystemRights -band $write) -ne 0 -and $rule.IdentityReference.Value -notin $trusted) {
          return $false
        }
      }
      if ($item -is [IO.FileInfo]) { $item = $item.Directory } else { $item = $item.Parent }
    }
    return $true
  } catch { return $false }
}

function Get-Index {
  $idx = @{}
  Get-ChildItem $Apps -Filter *.ico | ForEach-Object { $idx[$_.BaseName.ToLower()] = $_.FullName }
  foreach ($l in Get-Content (Join-Path $Base 'aliases.txt')) {
    $a, $t = $l -split ' ', 2
    $f = $idx[$t.ToLower()]
    if ($f -and -not $idx.ContainsKey($a.ToLower())) { $idx[$a.ToLower()] = $f }
  }
  $idx
}

function Find-Icon($idx, $nome, $exe) {
  $e = [IO.Path]::GetFileNameWithoutExtension($exe).ToLower()
  $n = $nome.ToLower()
  foreach ($k in @($Extra[$e], $e, ($n -replace '[\s_]+', '-'), ($n -replace '[\s_-]+', ''))) {
    if ($k -and $idx[$k]) { return $idx[$k] }
  }
}

function Get-Atalhos {
  $dirs = [Environment]::GetFolderPath('Desktop'),
          [Environment]::GetFolderPath('Programs'),
          "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"
  Get-ChildItem $dirs -Recurse -Filter *.lnk -ErrorAction SilentlyContinue
}

function Read-Backup {
  $b = @{ lnk = @{}; reg = @() }
  if (Test-Path $BackupFile) {
    $j = Get-Content $BackupFile -Raw -Encoding UTF8 | ConvertFrom-Json
    $j.lnk.PSObject.Properties | ForEach-Object { $b.lnk[$_.Name] = $_.Value }
    $b.reg = @($j.reg | Where-Object { $_ })
  }
  $b
}

function Save-Backup($b) { $b | ConvertTo-Json -Depth 4 | Set-Content $BackupFile -Encoding UTF8 }

function Set-Reg($b, $key, $name, $value) {
  # Guarda o valor original só na primeira vez, para o Restaurar voltar ao estado do Windows
  if (-not ($b.reg | Where-Object { $_.Key -eq $key -and $_.Name -eq $name })) {
    $existe = Test-Path $key
    $old = if ($existe) { (Get-ItemProperty $key -ErrorAction SilentlyContinue).$name } else { $null }
    $b.reg += [pscustomobject]@{ Key = $key; Name = $name; KeyExisted = $existe; Old = $old }
  }
  if (-not (Test-Path $key)) { New-Item $key -Force | Out-Null }
  Set-ItemProperty $key -Name $name -Value $value
}

function Update-Explorer {
  if (-not ('Shell32Notify' -as [type])) {
    Add-Type -Name Shell32Notify -MemberDefinition '[DllImport("shell32.dll")] public static extern void SHChangeNotify(int e, int f, IntPtr a, IntPtr b);'
  }
  [Shell32Notify]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)  # SHCNE_ASSOCCHANGED
  Start-Process -FilePath (Join-Path ([Environment]::SystemDirectory) 'ie4uinit.exe') -ArgumentList '-show' -WindowStyle Hidden -Wait
}

function Invoke-Aplicar([switch]$SoTestar) {
  $idx = Get-Index
  $b = Read-Backup
  $sh = New-Object -ComObject WScript.Shell
  $trocados = 0; $erros = 0; $sem = @(); $dock = @{}

  foreach ($f in Get-Atalhos) {
    $l = $sh.CreateShortcut($f.FullName)
    if ([IO.Path]::GetExtension($l.TargetPath) -ne '.exe') { continue }
    $ico = Find-Icon $idx $f.BaseName $l.TargetPath
    if ($SoTestar) { '{0,-45} {1}' -f $f.BaseName, $(if ($ico) { Split-Path $ico -Leaf } else { '-' }); continue }
    if (-not $ico) { $sem += $f.BaseName; continue }
    $dock[[IO.Path]::GetFileName($l.TargetPath).ToLower()] = $ico
    $novo = "$ico,0"
    if ($l.IconLocation -eq $novo) { continue }
    try {
      if (-not $b.lnk.ContainsKey($f.FullName)) { $b.lnk[$f.FullName] = $l.IconLocation }
      $l.IconLocation = $novo; $l.Save(); $trocados++
    } catch { $erros++ }
  }
  if ($SoTestar) { return }

  $cu = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID'
  Set-Reg $b "$cu\{20D04FE0-3AEA-1069-A2D8-08002B30309D}\DefaultIcon" '(default)' "$Sis\computer.ico"
  $lix = "$cu\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon"
  Set-Reg $b $lix '(default)' "$Sis\user-trash-full.ico,0"
  Set-Reg $b $lix 'Empty' "$Sis\user-trash.ico,0"
  Set-Reg $b $lix 'Full' "$Sis\user-trash-full.ico,0"
  # File Explorer: Downloads, Desktop, Documents, Pictures, Music and Videos use
  # individual Tahoe icons; these are per-user shell overrides and are backed up too.
  foreach ($folder in $ExplorerFolders) {
    $icon = Join-Path $(if ($folder.Dir -eq 'apps') { $Apps } else { $Sis }) "$($folder.Icon).ico"
    if (Test-Path $icon) {
      $key = "HKCU:\Software\Classes\CLSID\$($folder.Id)\DefaultIcon"
      Set-Reg $b $key '(default)' "$icon,0"
    }
  }
  $si = 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Shell Icons'
  Set-Reg $b $si '3' "$Sis\folder.ico,0"
  Set-Reg $b $si '4' "$Sis\folder-open.ico,0"
  foreach ($d in [IO.DriveInfo]::GetDrives()) {
    $ico = switch ($d.DriveType) {
      'Fixed'     { if ($d.Name -eq "$env:SystemDrive\") { 'drive-harddisk-root' } else { 'drive-harddisk' } }
      'Removable' { 'drive-removable-media-usb' }
      'CDRom'     { 'drive-optical' }
    }
    if ($ico) { Set-Reg $b "HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\DriveIcons\$($d.Name[0])\DefaultIcon" '(default)' "$Sis\$ico.ico" }
  }

  # ArcDockWin lê o ícone direto do .exe; ele usa este arquivo quando existe
  if (Test-Path $DockPinned) {
    foreach ($p in Get-Content $DockPinned | Where-Object { $_ -match '\.exe$' }) {
      $ico = Find-Icon $idx ([IO.Path]::GetFileNameWithoutExtension($p)) $p
      if ($ico) { $dock[[IO.Path]::GetFileName($p).ToLower()] = $ico }
    }
  }
  $dock['start'] = $idx['view-app-grid']  # botão Iniciar da dock
  # Ajustes pessoais (nome.exe=C:\caminho\icone.ico) têm prioridade sobre o tema e
  # sobrevivem às reaplicações, que reescrevem o icons.txt da dock do zero.
  $custom = Join-Path $Base 'icons-custom.txt'
  if (Test-Path $custom) {
    foreach ($l in Get-Content $custom -Encoding UTF8) {
      $k, $v = $l -split '=', 2
      if ($k -and $v -and -not $k.StartsWith('#') -and (Test-Path $v.Trim())) { $dock[$k.Trim().ToLower()] = $v.Trim() }
    }
  }
  $txt = ($dock.GetEnumerator() | Sort-Object Name | ForEach-Object { "$($_.Name)=$($_.Value)" }) -join "`r`n"
  if ((Test-Path (Split-Path $DockIcons)) -and (-not (Test-Path $DockIcons) -or [IO.File]::ReadAllText($DockIcons) -ne $txt)) {
    [IO.File]::WriteAllText($DockIcons, $txt)  # sem BOM: a dock lê o arquivo direto
  }

  Save-Backup $b
  Update-Explorer
  if ($UseZhTw) {
    $suffix = if ($erros) { ", $erros $($UiText['com erro'])" } else { '' }
    return "$trocados $($UiText['atalho(s) trocado(s)'])$suffix"
  }
  "{0} atalho(s) trocado(s){1}" -f $trocados, $(if ($erros) { ", $erros com erro" } else { '' })
}

function Invoke-Restaurar {
  $b = Read-Backup
  $sh = New-Object -ComObject WScript.Shell
  # A lista de destinos vem do próprio tema, nunca do backup.
  $allowed = @{}
  $root = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer'
  $allowed["$root\CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}\DefaultIcon"] = @('(default)')
  $allowed["$root\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon"] = @('(default)', 'Empty', 'Full')
  $allowed["$root\Shell Icons"] = @('3','4')
  foreach ($folder in $ExplorerFolders) {
    $allowed["HKCU:\Software\Classes\CLSID\$($folder.Id)\DefaultIcon"] = @('(default)')
  }
  foreach ($letter in 65..90) {
    $allowed["$root\DriveIcons\$([char]$letter)\DefaultIcon"] = @('(default)')
  }
  foreach ($file in Get-Atalhos) {
    if ($b.lnk.ContainsKey($file.FullName)) {
      $link = $sh.CreateShortcut($file.FullName)
      $link.IconLocation = $b.lnk[$file.FullName]
      $link.Save()
    }
  }
  $ignored = $false
  foreach ($r in $b.reg) {
    if ($r.Key -isnot [string] -or $r.Name -isnot [string] -or !$allowed.ContainsKey($r.Key) -or
        $allowed[$r.Key] -notcontains $r.Name) { $ignored = $true; continue }
    if (!(Test-Path -LiteralPath $r.Key)) { continue }
    if ($null -eq $r.Old) {
      Remove-ItemProperty -LiteralPath $r.Key -Name $r.Name -ErrorAction SilentlyContinue
    } elseif ($r.Old -is [string]) {
      Set-ItemProperty -LiteralPath $r.Key -Name $r.Name -Value $r.Old
    }
  }
  if ($ignored) {
    Write-Warning 'Backup conservado. Entradas fora do tema por usuário, incluindo as antigas de HKLM, foram ignoradas.'
  } else {
    Remove-Item -LiteralPath $BackupFile -ErrorAction SilentlyContinue
  }
  Remove-Item -LiteralPath $DockIcons -ErrorAction SilentlyContinue
  Update-Explorer
  Get-UiText 'Ícones originais do Windows restaurados'
}

if ($Testar) { Invoke-Aplicar -SoTestar; return }

# Só o registro de uma tarefa limitada pode ser solicitado em uma sessão elevada,
# inclusive para substituir uma instalação antiga. As operações do tema são por usuário.
if ((Test-Admin) -and !$Instalar) {
  throw 'Execute o tema em uma sessão comum do Windows.'
}
if ($Instalar) {
  $ErrorActionPreference = 'Stop'
  if (-not (Test-TrustedScriptPath $PSCommandPath)) {
    throw 'Instalação recusada: coloque o tema em uma pasta protegida contra alterações por outras contas e execute novamente.'
  }
  $oldTask = Get-ScheduledTask -TaskName $TaskName -TaskPath '\' -ErrorAction SilentlyContinue
  if ($oldTask -and $oldTask.State -eq 'Running') {
    Stop-ScheduledTask -InputObject $oldTask
  }
  $psExe = Join-Path ([Environment]::SystemDirectory) 'WindowsPowerShell\v1.0\powershell.exe'
  $acao = New-ScheduledTaskAction -Execute $psExe -Argument "-NoProfile -WindowStyle Hidden -File `"$PSCommandPath`""
  $gat  = New-ScheduledTaskTrigger -AtLogOn -User "$env:USERDOMAIN\$env:USERNAME"
  $cfg  = New-ScheduledTaskSettingsSet -ExecutionTimeLimit 0 -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
  Register-ScheduledTask -TaskName $TaskName -Action $acao -Trigger $gat -Settings $cfg -RunLevel Limited -User "$env:USERDOMAIN\$env:USERNAME" -Force | Out-Null
  Start-ScheduledTask -TaskName $TaskName
  return
}
if ($Desinstalar) {
  Stop-ScheduledTask -TaskName $TaskName -TaskPath '\' -ErrorAction SilentlyContinue
  Invoke-Restaurar | Out-Null
  Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false -ErrorAction SilentlyContinue
  return
}
if ($Restaurar) { Invoke-Restaurar; return }

# ---------- Bandeja ----------
$mutex = New-Object Threading.Mutex($false, 'Global\IconesTahoe')
if (-not $mutex.WaitOne(0)) { return }  # já está rodando

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$horas = 6
if (Test-Path $ConfigFile) { $horas = (Get-Content $ConfigFile -Raw | ConvertFrom-Json).horas }

$tray = New-Object Windows.Forms.NotifyIcon
$tray.Icon = New-Object Drawing.Icon (Join-Path $Apps 'preferences-desktop-icons.ico')
$tray.Text = Get-UiText 'Ícones Tahoe'
$tray.Visible = $true
$timer = New-Object Windows.Forms.Timer

function Aplicar-Agora {
  $tray.Text = "$(Get-UiText 'Ícones Tahoe'): $(Get-UiText 'aplicando...')"
  $msg = Invoke-Aplicar
  $tray.Text = Get-UiText 'Ícones Tahoe'
  $tray.ShowBalloonTip(3000, (Get-UiText 'Ícones Tahoe'), $msg, 'Info')
}

function Set-Intervalo($h) {
  $script:horas = $h
  @{ horas = $h } | ConvertTo-Json | Set-Content $ConfigFile
  $timer.Stop()
  if ($h -gt 0) { $timer.Interval = $h * 3600000; $timer.Start() }
  foreach ($i in $menuIntervalo.DropDownItems) { $i.Checked = ($i.Tag -eq $h) }
}

$menu = New-Object Windows.Forms.ContextMenuStrip
$menu.Items.Add((Get-UiText 'Aplicar agora'), $null, { Aplicar-Agora }) | Out-Null
$menuIntervalo = New-Object Windows.Forms.ToolStripMenuItem (Get-UiText 'Aplicar automaticamente')
foreach ($h in 1, 3, 6, 12, 24, 0) {
  $txt = if ($h -eq 0) { Get-UiText 'Desligado' } elseif ($h -eq 1) { Get-UiText 'A cada 1 hora' } elseif ($UseZhTw) { "每 $h 小時" } else { "A cada $h horas" }
  $it = New-Object Windows.Forms.ToolStripMenuItem $txt
  $it.Tag = $h
  $it.Add_Click({ param($s) Set-Intervalo $s.Tag })
  $menuIntervalo.DropDownItems.Add($it) | Out-Null
}
$menu.Items.Add($menuIntervalo) | Out-Null
$menu.Items.Add('-') | Out-Null
$menu.Items.Add((Get-UiText 'Restaurar ícones do Windows'), $null, {
  $timer.Stop(); foreach ($i in $menuIntervalo.DropDownItems) { $i.Checked = $false }
  $tray.ShowBalloonTip(3000, (Get-UiText 'Ícones Tahoe'), (Invoke-Restaurar), 'Info')
}) | Out-Null
$menu.Items.Add((Get-UiText 'Sair'), $null, { $timer.Stop(); $tray.Visible = $false; [Windows.Forms.Application]::Exit() }) | Out-Null
$tray.ContextMenuStrip = $menu
$tray.Add_MouseDoubleClick({ Aplicar-Agora })
$timer.Add_Tick({ Aplicar-Agora })

Set-Intervalo $horas
Aplicar-Agora
[Windows.Forms.Application]::Run()
$tray.Dispose()
$mutex.ReleaseMutex()

