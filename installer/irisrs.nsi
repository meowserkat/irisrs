; IrisRS setup program (NSIS). Built by .github/workflows/irisrs-windows.yml:
;   makensis /DVERSION=x.y.z /DSTAGE=<folder with irisrs.exe, ffmpeg.exe, curl.exe, ...> irisrs.nsi
; Installs the program to Program Files, settings/database to C:\ProgramData\IrisRS,
; registers the "IrisRS NVR" Windows service (automatic start) and an uninstaller.
Unicode true
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\IrisRS"

Name "IrisRS ${VERSION}"
OutFile "IrisRS-Setup-${VERSION}.exe"
InstallDir "$PROGRAMFILES64\IrisRS"
InstallDirRegKey HKLM "${UNKEY}" "InstallLocation"
RequestExecutionLevel admin
BrandingText "IrisRS ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "IrisRS"
VIAddVersionKey "FileDescription" "IrisRS NVR setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "IrisRS"

!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "IrisRS ${VERSION} setup"
!define MUI_WELCOMEPAGE_TEXT "This installs IrisRS, a video surveillance recorder (NVR), as a Windows service that starts automatically with Windows.$\r$\n$\r$\nEverything it needs is included (ffmpeg and curl) — nothing else has to be installed.$\r$\n$\r$\nIf IrisRS is already installed, it is upgraded: settings, cameras and recordings are kept."
!define MUI_FINISHPAGE_TITLE "IrisRS is installed and running"
!define MUI_FINISHPAGE_TEXT "IrisRS runs as the Windows service $\"IrisRS NVR$\" and starts automatically with Windows.$\r$\n$\r$\nWeb interface: https://localhost:8081/ Log in here first and change the default password: until then nobody can log in from other computers (https://<this server's address>:8081/).$\r$\n$\r$\nSettings and database: C:\ProgramData\IrisRS$\r$\nRecordings (default): C:\irisrs_recordings"
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Open the IrisRS web interface"
!define MUI_FINISHPAGE_RUN_FUNCTION OpenWeb
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "IrisRS needs 64-bit Windows."
    Abort
  ${EndIf}
  SetRegView 64
FunctionEnd
Function un.onInit
  SetRegView 64
FunctionEnd

Function OpenWeb
  ExecShell "open" "https://localhost:8081/"
FunctionEnd

Section "IrisRS" SecMain
  SectionIn RO
  SetShellVarContext all
  ; upgrade: stop the running service / any IrisRS window so the files can be replaced
  DetailPrint "Stopping IrisRS if it is running..."
  nsExec::ExecToLog 'sc.exe stop IrisRS'
  Sleep 4000
  nsExec::ExecToLog 'taskkill.exe /im irisrs.exe /f'
  Sleep 1000

  SetOutPath "$INSTDIR"
  File "${STAGE}\irisrs.exe"
  File "${STAGE}\ffmpeg.exe"
  File "${STAGE}\curl.exe"
  File "${STAGE}\curl-ca-bundle.crt"
  File "${STAGE}\README.md"
  File "${STAGE}\CHANGELOG.md"
  File "${STAGE}\LICENSE-ffmpeg.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateDirectory "$APPDATA\IrisRS"
  ; The settings folder holds camera and user passwords and the HTTPS key: only the service
  ; (Local System) and administrators may read it, not every user of this computer.
  DetailPrint "Restricting access to the settings folder..."
  ; not when the folder is a link (0x400) that another user may have made: this would change the folder
  ; it points to. The service installation below then refuses or warns.
  System::Call 'kernel32::GetFileAttributes(t "$APPDATA\IrisRS") i .r1'
  IntOp $1 $1 & 0x400
  ${If} $1 = 0
    nsExec::ExecToLog 'icacls "$APPDATA\IrisRS" /inheritance:r /grant:r *S-1-5-18:(OI)(CI)F *S-1-5-32-544:(OI)(CI)F /Q'
  ${EndIf}
  DetailPrint "Installing the IrisRS NVR Windows service..."
  nsExec::ExecToLog '"$INSTDIR\irisrs.exe" --install-service "$APPDATA\IrisRS\irisrs.json"'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_ICONEXCLAMATION "The IrisRS service could not be installed or started (code $0). See the details above. You can try again later from an administrator command prompt:$\r$\n$\"$INSTDIR\irisrs.exe$\" --install-service $\"$APPDATA\IrisRS\irisrs.json$\""
  ${EndIf}

  ; Start menu
  CreateDirectory "$SMPROGRAMS\IrisRS"
  WriteINIStr "$SMPROGRAMS\IrisRS\IrisRS web interface.url" "InternetShortcut" "URL" "https://localhost:8081/"
  CreateShortcut "$SMPROGRAMS\IrisRS\IrisRS settings folder.lnk" "$APPDATA\IrisRS"
  CreateShortcut "$SMPROGRAMS\IrisRS\Uninstall IrisRS.lnk" "$INSTDIR\uninstall.exe"

  ; Apps & features
  WriteRegStr HKLM "${UNKEY}" "DisplayName" "IrisRS NVR"
  WriteRegStr HKLM "${UNKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNKEY}" "Publisher" "IrisRS"
  WriteRegStr HKLM "${UNKEY}" "DisplayIcon" "$INSTDIR\irisrs.exe"
  WriteRegStr HKLM "${UNKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNKEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNKEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKLM "${UNKEY}" "URLInfoAbout" "https://localhost:8081/"
  WriteRegDWORD HKLM "${UNKEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNKEY}" "NoRepair" 1
  WriteRegDWORD HKLM "${UNKEY}" "EstimatedSize" 200000
SectionEnd

Section "Uninstall"
  SetShellVarContext all
  DetailPrint "Removing the IrisRS NVR Windows service..."
  nsExec::ExecToLog '"$INSTDIR\irisrs.exe" --uninstall-service'
  nsExec::ExecToLog 'sc.exe stop IrisRS'
  Sleep 2000
  nsExec::ExecToLog 'sc.exe delete IrisRS'
  nsExec::ExecToLog 'netsh.exe advfirewall firewall delete rule name=IrisRS'
  nsExec::ExecToLog 'taskkill.exe /im irisrs.exe /f'
  Sleep 1000

  Delete "$INSTDIR\irisrs.exe"
  Delete "$INSTDIR\ffmpeg.exe"
  Delete "$INSTDIR\curl.exe"
  Delete "$INSTDIR\curl-ca-bundle.crt"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\CHANGELOG.md"
  Delete "$INSTDIR\LICENSE-ffmpeg.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  RMDir /r "$SMPROGRAMS\IrisRS"
  DeleteRegKey HKLM "${UNKEY}"

  ; settings and database: kept unless the user says otherwise (silent uninstall keeps them)
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also delete the IrisRS settings, cameras, users and database in $APPDATA\IrisRS?$\r$\n$\r$\nChoose No to keep them for a later reinstall. Recordings (C:\irisrs_recordings or your chosen folders) are never deleted." /SD IDNO IDNO keep
    RMDir /r "$APPDATA\IrisRS"
  keep:
SectionEnd
