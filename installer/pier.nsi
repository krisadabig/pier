; Pier installer. Built by scripts\release.ps1:  makensis /DVERSION=x.y.z /DEXE=<pier.exe> /DOUT=<setup.exe> installer\pier.nsi
; Per-user only (no admin prompt), so the built-in updater can replace pier.exe without admin rights.

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user
ManifestDPIAware true

!include "MUI2.nsh"

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\Pier"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"

Name "Pier"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Pier"
InstallDirRegKey HKCU "${UNINST}" "InstallLocation"
BrandingText "Pier ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Pier"
VIAddVersionKey "FileDescription" "Pier installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "krisadabig, AGPL-3.0"

!define MUI_ICON "..\assets\pier.ico"
!define MUI_UNICON "..\assets\pier.ico"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TEXT "Pier is a floating button with a pie menu for your apps, folders and downloads.$\r$\n$\r$\nIt installs just for you, so Windows won't ask for administrator rights.$\r$\n$\r$\nClick Next to continue."
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_FINISHPAGE_RUN "$INSTDIR\pier.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start Pier now"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Pier must not be running while its exe is replaced or removed.
!macro QuitPier
  IfFileExists "$INSTDIR\pier.exe" 0 +2
    ExecWait '"$INSTDIR\pier.exe" --quit'
  Sleep 800
  nsExec::Exec 'taskkill /F /IM pier.exe'
  Pop $0
!macroend

Section "Pier" SecMain
  SectionIn RO
  !insertmacro QuitPier
  SetOutPath "$INSTDIR"
  File "/oname=pier.exe" "${EXE}"
  File "/oname=LICENSE.txt" "..\LICENSE"
  File "/oname=THIRD_PARTY_NOTICES.md" "..\THIRD_PARTY_NOTICES.md"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${UNINST}" "DisplayName" "Pier"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\pier.exe"
  WriteRegStr HKCU "${UNINST}" "Publisher" "krisadabig"
  WriteRegStr HKCU "${UNINST}" "URLInfoAbout" "https://github.com/krisadabig/pier"
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINST}" "EstimatedSize" 1300
SectionEnd

Section "Start menu shortcut" SecMenu
  CreateShortcut "$SMPROGRAMS\Pier.lnk" "$INSTDIR\pier.exe"
SectionEnd

Section /o "Start Pier when Windows starts" SecAuto
  ; Same value Pier's own "Start with Windows" menu item writes.
  WriteRegStr HKCU "${RUN}" "Pier" '"$INSTDIR\pier.exe"'
SectionEnd

Section "Uninstall"
  !insertmacro QuitPier
  Delete "$INSTDIR\pier.exe"
  Delete "$INSTDIR\pier.new.exe"
  Delete "$INSTDIR\pier.old.exe"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.md"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Pier.lnk"
  DeleteRegValue HKCU "${RUN}" "Pier"
  DeleteRegKey HKCU "${UNINST}"
  Delete "$TEMP\pier.log"
  IfSilent keep
  MessageBox MB_YESNO|MB_ICONQUESTION "Also delete your Pier settings (menu, button size and position)?$\r$\n$\r$\nChoose No to keep them in case you install Pier again." /SD IDNO IDNO keep
    RMDir /r "$APPDATA\Pier"
  keep:
SectionEnd
