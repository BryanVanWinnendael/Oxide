; The Oxide Board installer: a per-user NSIS setup that Oxide Hub finds under
; its uninstall key. Built by .github/workflows/release.yml.

!ifndef VERSION
  !define VERSION "1.0.0"
!endif
!define IDENTIFIER "com.bryanvanwinnendael.oxideboard"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${IDENTIFIER}"
!define EXE "oxide-board.exe"

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
Name "Oxide Board"
OutFile "${__FILEDIR__}\..\build\windows-amd64\oxide-board-setup-${VERSION}-amd64.exe"
InstallDir "$LOCALAPPDATA\Programs\oxide-board"
RequestExecutionLevel user
BrandingText " "
!define MUI_ICON "${__FILEDIR__}\..\assets\icon.ico"
!define MUI_UNICON "${__FILEDIR__}\..\assets\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Create a desktop shortcut"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateDesktopShortcut
!include "MUI2.nsh"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Oxide Board"
VIAddVersionKey "FileDescription" "Oxide Board Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

; Quits the app running from the folder on the stack (close-app.ps1): it
; asks its windows to close, then stops what still runs. A silent install
; or uninstall (/S), as an update runs, does not ask first.
Function CloseApp
  Exch $0
  Push $1
  Push $2
  StrCpy $1 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  IfFileExists $1 +2
  StrCpy $1 "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
  IfFileExists $1 0 done
  InitPluginsDir
  File "/oname=$PLUGINSDIR\close-app.ps1" "${__FILEDIR__}\close-app.ps1"
  System::Call 'Kernel32::SetEnvironmentVariable(t "OXIDE_BOARD_APP_SCRIPT", t "$PLUGINSDIR\close-app.ps1")'
  System::Call 'Kernel32::SetEnvironmentVariable(t "OXIDE_BOARD_APP_DIR", t r0)'
  IfSilent close
  System::Call 'Kernel32::SetEnvironmentVariable(t "OXIDE_BOARD_APP_CHECK", t "1")'
  nsExec::Exec '"$1" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "& ([scriptblock]::Create([IO.File]::ReadAllText($$env:OXIDE_BOARD_APP_SCRIPT)))"'
  Pop $2
  System::Call 'Kernel32::SetEnvironmentVariable(t "OXIDE_BOARD_APP_CHECK", t "")'
  StrCmp $2 "2" 0 done
  MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "Oxide Board is running. Close it to continue?" IDOK close
  Abort
  close:
  nsExec::Exec '"$1" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "& ([scriptblock]::Create([IO.File]::ReadAllText($$env:OXIDE_BOARD_APP_SCRIPT)))"'
  Pop $2
  StrCmp $2 "1" 0 done
  MessageBox MB_OK|MB_ICONSTOP "Oxide Board is still running. Quit it, then try again." /SD IDOK
  SetErrorLevel 2
  Quit
  done:
  Pop $2
  Pop $1
  Pop $0
FunctionEnd
; Quits the app running from the folder on the stack (close-app.ps1): it
; asks its windows to close, then stops what still runs. A silent install
; or uninstall (/S), as an update runs, does not ask first.
Function un.CloseApp
  Exch $0
  Push $1
  Push $2
  StrCpy $1 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  IfFileExists $1 +2
  StrCpy $1 "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
  IfFileExists $1 0 done
  InitPluginsDir
  File "/oname=$PLUGINSDIR\close-app.ps1" "${__FILEDIR__}\close-app.ps1"
  System::Call 'Kernel32::SetEnvironmentVariable(t "OXIDE_BOARD_APP_SCRIPT", t "$PLUGINSDIR\close-app.ps1")'
  System::Call 'Kernel32::SetEnvironmentVariable(t "OXIDE_BOARD_APP_DIR", t r0)'
  IfSilent close
  System::Call 'Kernel32::SetEnvironmentVariable(t "OXIDE_BOARD_APP_CHECK", t "1")'
  nsExec::Exec '"$1" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "& ([scriptblock]::Create([IO.File]::ReadAllText($$env:OXIDE_BOARD_APP_SCRIPT)))"'
  Pop $2
  System::Call 'Kernel32::SetEnvironmentVariable(t "OXIDE_BOARD_APP_CHECK", t "")'
  StrCmp $2 "2" 0 done
  MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "Oxide Board is running. Close it to continue?" IDOK close
  Abort
  close:
  nsExec::Exec '"$1" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "& ([scriptblock]::Create([IO.File]::ReadAllText($$env:OXIDE_BOARD_APP_SCRIPT)))"'
  Pop $2
  StrCmp $2 "1" 0 done
  MessageBox MB_OK|MB_ICONSTOP "Oxide Board is still running. Quit it, then try again." /SD IDOK
  SetErrorLevel 2
  Quit
  done:
  Pop $2
  Pop $1
  Pop $0
FunctionEnd
Section
  Push "$INSTDIR"
  Call CloseApp
  SetOutPath "$INSTDIR"
  File "${__FILEDIR__}\..\target\release\${EXE}"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortCut "$SMPROGRAMS\Oxide Board.lnk" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "Oxide Board"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

; The finish page offers it, so silent installs (/S) make none.
Function CreateDesktopShortcut
  SetOutPath "$INSTDIR"
  CreateShortCut "$DESKTOP\Oxide Board.lnk" "$INSTDIR\${EXE}"
FunctionEnd

; Deletes the shortcut on the stack, trying again for 5 s while Explorer
; still holds it.
Function un.DeleteShortcut
  Exch $0
  Push $1
  StrCpy $1 50
  retry:
    ClearErrors
    Delete $0
    IfErrors 0 done
    IntOp $1 $1 - 1
    IntCmp $1 0 done
    Sleep 100
    Goto retry
  done:
  Pop $1
  Pop $0
FunctionEnd

Section "Uninstall"
  Push "$INSTDIR"
  Call un.CloseApp
  Push "$SMPROGRAMS\Oxide Board.lnk"
  Call un.DeleteShortcut
  Push "$DESKTOP\Oxide Board.lnk"
  Call un.DeleteShortcut
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  ; Last, so that the app's folder is gone once the uninstall is done.
  RMDir /r "$INSTDIR"
SectionEnd