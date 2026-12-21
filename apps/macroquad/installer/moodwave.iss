; ============================================================================
; Moodwave Windows installer (Inno Setup 6)
; ============================================================================
; Produces a single setup .exe (installer/dist/) that:
;
;   * installs sensme-poc.exe + assets/ into the chosen program folder — the
;     shell resolves assets/ relative to its CWD, so the shortcut below sets
;     WorkingDir to {app} (see apps/macroquad/README.md "Build & run");
;   * asks on the "Select Additional Tasks" page whether to create a desktop
;     shortcut (default: yes). The shortcut's icon is installer/app.ico — the
;     Moodwave web mark, the same artwork as apps/web/public/icons/icon-512.png
;     (the web shell's PWA icon). The exe carries the same mark embedded
;     (build.rs + winres), so Explorer/taskbar/"Apps & Features" match;
;   * registers a standard uninstaller (unins000.exe) under Windows
;     "Apps & Features" — uninstalling removes the program files and the
;     desktop shortcut the installer created.
;
; Build with installer/build_installer.bat (MSVC release build + ISCC). The
; app version is injected from apps/macroquad/Cargo.toml via /DMyAppVersion so
; the installer, the exe's embedded version and this script never drift; the
; fallback below keeps a bare `ISCC moodwave.iss` run working.
; ============================================================================

#define MyAppName "Moodwave"
#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif
#define MyAppExeName "sensme-poc.exe"

[Setup]
; Stable per-product AppId: upgrades replace older installs instead of
; piling up. Do not regenerate per release.
AppId={{947CEF99-7ACF-45BD-A7F4-6E730FFA4C64}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
VersionInfoVersion={#MyAppVersion}
VersionInfoDescription={#MyAppName} channels shell
DefaultDirName={autopf}\{#MyAppName}
DisableProgramGroupPage=yes
OutputDir=dist
OutputBaseFilename={#MyAppName}-{#MyAppVersion}-Setup
; The setup .exe itself shows the Moodwave mark.
SetupIconFile=app.ico
; "Apps & Features" shows the app's icon (the exe carries the web mark).
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName} {#MyAppVersion}
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
PrivilegesRequired=admin
WizardStyle=modern
Compression=lzma2/ultra64
SolidCompression=yes
CloseApplications=yes

[Tasks]
; The "ask": shown on the wizard's "Select Additional Tasks" page. Checked by
; default; unchecking skips the desktop shortcut.
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
; Release binary (workspace target dir at the repo root — three levels up
; from installer/; built by build_installer.bat).
Source: "..\..\..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
; Runtime assets loaded relative to the process CWD — explicit groups only:
; covers/ (PoC-era test art) and dev docs are NOT shipped. Album art is
; extracted from the user's library at runtime; tracks without art get the
; synthesized placeholder (src/placeholder.rs). Shaders are compiled into
; the binary, so shaders/ is not shipped either.
Source: "..\assets\bg\*"; DestDir: "{app}\assets\bg"; Flags: ignoreversion
Source: "..\assets\bg_day.png"; DestDir: "{app}\assets"; Flags: ignoreversion
Source: "..\assets\fonts\*"; DestDir: "{app}\assets\fonts"; Flags: ignoreversion
; Shortcut/installer icon (the Moodwave web mark).
Source: "app.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; Desktop shortcut for the user who runs the installer ({userdesktop} — an
; all-users install would otherwise place it on the shared Public Desktop).
; WorkingDir is {app} because the shell loads assets/ relative to its CWD.
; IconFilename is explicit; the exe carries the same mark embedded, so both
; paths agree.
Name: "{userdesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; IconFilename: "{app}\app.ico"; Tasks: desktopicon; Comment: "{#MyAppName} channels shell"

[Run]
Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent