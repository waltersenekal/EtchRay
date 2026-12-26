; Inno Setup script for the EtchRay Windows installer.
;
; Built by scripts/windows-installer.py, which passes the release version, staged files,
; output location and generated icon/wizard artwork as /D preprocessor definitions.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef StageDir
  #define StageDir "..\dist\EtchRay-windows-x86_64"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif
#ifndef OutputBaseFilename
  #define OutputBaseFilename "EtchRay-windows-x86_64-setup"
#endif
#ifndef SetupIcon
  #define SetupIcon "..\assets\icons\etchray.ico"
#endif
#ifndef WizardImage
  #define WizardImage "..\assets\windows\installer-welcome.bmp"
#endif
#ifndef WizardSmallImage
  #define WizardSmallImage "..\assets\windows\installer-small.bmp"
#endif

[Setup]
; Keep this AppId fixed: it is how Windows and later installers recognise the same installation.
AppId={{7B1C4F2E-8D3A-4E6B-9A51-3C2F7D8E9A10}
AppName=EtchRay
AppVersion={#AppVersion}
AppVerName=EtchRay {#AppVersion}
AppPublisher=EtchRay contributors
AppPublisherURL=https://etchray.com/
AppSupportURL=https://github.com/waltersenekal/EtchRay/issues
AppUpdatesURL=https://github.com/waltersenekal/EtchRay/releases/latest
AppComments=Design, prepare and run jobs on laser cutters and engravers
AppContact=https://github.com/waltersenekal/EtchRay/issues
VersionInfoVersion={#AppVersion}
VersionInfoCompany=EtchRay contributors
VersionInfoDescription=EtchRay installer
VersionInfoProductName=EtchRay
VersionInfoProductVersion={#AppVersion}
VersionInfoCopyright=GPL-3.0-or-later; EtchRay contributors

; Default to a per-user install (no administrator prompt), but let the user choose "all users"
; on the Select Setup Install Mode screen; that option installs under Program Files with UAC.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DefaultDirName={autopf}\EtchRay
DefaultGroupName=EtchRay
DisableProgramGroupPage=yes
AllowNoIcons=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
CloseApplications=yes
RestartApplications=no
ChangesAssociations=yes
SetupMutex=EtchRaySetup

; A modern wizard with the EtchRay sidebar logo on the welcome and finish pages and the small
; logo on every inner page.
WizardStyle=modern dynamic
WizardResizable=no
WizardImageFile={#WizardImage}
WizardSmallImageFile={#WizardSmallImage}
SetupIconFile={#SetupIcon}
UninstallDisplayIcon={app}\etchray.exe
UninstallDisplayName=EtchRay {#AppVersion}

LicenseFile={#StageDir}\LICENSE
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
Compression=lzma2/max
SolidCompression=yes
ShowLanguageDialog=no
DisableWelcomePage=no
DisableReadyPage=no
DisableFinishedPage=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Messages]
WelcomeLabel1=Welcome to EtchRay Setup
WelcomeLabel2=This will install [name/ver] on this PC. You can choose to install it for yourself or for all users.%n%nEtchRay is free software for designing, preparing and running jobs on laser cutters and engravers.
PrivilegesRequiredOverrideTitle=Choose how to install EtchRay
PrivilegesRequiredOverrideInstruction=Choose who can use EtchRay
PrivilegesRequiredOverrideText1=EtchRay can be installed for all users (requires administrator permission), or for you only.
PrivilegesRequiredOverrideText2=EtchRay can be installed for you only, or for all users (requires administrator permission).
PrivilegesRequiredOverrideAllUsers=Install for &all users (admin, Program Files)
PrivilegesRequiredOverrideAllUsersRecommended=Install for &all users (recommended, Program Files)
PrivilegesRequiredOverrideCurrentUser=Install for &me only (no administrator permission needed)
PrivilegesRequiredOverrideCurrentUserRecommended=Install for &me only (recommended, no administrator permission needed)
FinishedHeadingLabel=EtchRay is ready to use
FinishedLabel=Setup has finished installing [name]. Start EtchRay from the Start menu or the desktop shortcut.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "Shortcuts:"; Flags: checkedonce
Name: "fileassoc"; Description: "Associate .etchray project files with EtchRay"; GroupDescription: "Windows integration:"; Flags: checkedonce

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\EtchRay\EtchRay"; Filename: "{app}\etchray.exe"; WorkingDir: "{app}"; Comment: "Design, prepare and run laser jobs"
Name: "{autoprograms}\EtchRay\EtchRay User Manual"; Filename: "{app}\EtchRay-User-Manual.pdf"
Name: "{autoprograms}\EtchRay\Uninstall EtchRay"; Filename: "{uninstallexe}"
Name: "{autodesktop}\EtchRay"; Filename: "{app}\etchray.exe"; WorkingDir: "{app}"; Comment: "Design, prepare and run laser jobs"; Tasks: desktopicon

[Registry]
; HKA maps to HKCU for a per-user install and HKLM for an all-users install, so detection and
; file associations work for every user in both modes.
Root: HKA; Subkey: "Software\EtchRay"; ValueType: string; ValueName: "InstallDir"; ValueData: "{app}"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\EtchRay"; ValueType: string; ValueName: "Version"; ValueData: "{#AppVersion}"; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKA; Subkey: "Software\Classes\.etchray"; ValueType: string; ValueName: ""; ValueData: "EtchRay.Project"; Flags: uninsdeletevalue; Tasks: fileassoc
Root: HKA; Subkey: "Software\Classes\EtchRay.Project"; ValueType: string; ValueName: ""; ValueData: "EtchRay project"; Flags: uninsdeletekey; Tasks: fileassoc
Root: HKA; Subkey: "Software\Classes\EtchRay.Project\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\etchray.exe,0"; Flags: uninsdeletekey; Tasks: fileassoc
Root: HKA; Subkey: "Software\Classes\EtchRay.Project\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\etchray.exe"" ""%1"""; Flags: uninsdeletekey; Tasks: fileassoc

[Run]
Filename: "{app}\etchray.exe"; Description: "Launch EtchRay"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent
