Unicode True
!include "MUI2.nsh"
!include "FileFunc.nsh"

!define APP_NAME "Native Code"
!define APP_EXE "native-code.exe"
!define APP_ID "ai.esagra.nativecode"
!define APP_REG "Software\Native Code"
!define UNINSTALL_REG "Software\Microsoft\Windows\CurrentVersion\Uninstall\NativeCode"

Name "${APP_NAME}"
OutFile "@OUTFILE@"
InstallDir "$LOCALAPPDATA\Programs\Native Code"
InstallDirRegKey HKCU "${APP_REG}" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "@WINDOWS_VERSION@"
VIAddVersionKey /LANG=1033 "ProductName" "${APP_NAME}"
VIAddVersionKey /LANG=1033 "ProductVersion" "@VERSION@"
VIAddVersionKey /LANG=1033 "FileVersion" "@VERSION@"
VIAddVersionKey /LANG=1033 "FileDescription" "Native Code installer"
VIAddVersionKey /LANG=1033 "CompanyName" "Native Code"
VIAddVersionKey /LANG=1033 "LegalCopyright" "Copyright (c) 2026 eSagra and Native Code contributors"

!define MUI_ICON "@ICON@"
!define MUI_UNICON "@ICON@"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "Welcome to Native Code"
!define MUI_WELCOMEPAGE_TEXT "This installs Native Code for the current user (no administrator rights required).$\r$\n$\r$\nNative Code installs in your user profile and keeps your data when you uninstall unless you explicitly ask to remove it."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var UpdatePID
Var HadPrevious
Var DeleteUserData

Function .onInit
  StrCpy $DeleteUserData "0"
  ${GetParameters} $R0
  ${GetOptions} $R0 "/UPDATEPID=" $UpdatePID
  ${GetOptions} $R0 "/DELETEUSERDATA=" $R1
  StrCmp $R1 "" +2
    StrCpy $DeleteUserData "1"
  StrCmp $UpdatePID "" ready
  System::Call 'kernel32::OpenProcess(i 0x00100000, i 0, i $UpdatePID) p .r1'
  StrCmp $1 0 ready
  System::Call 'kernel32::WaitForSingleObject(p r1, i 120000) i .r2'
  System::Call 'kernel32::CloseHandle(p r1)'
  StrCmp $2 0 ready
  Abort "Native Code did not close. Please try updating again."
  ready:
FunctionEnd

Section "Native Code"
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  ClearErrors
  File /oname=native-code.next.exe "@STAGE@\native-code.exe"
  IfErrors install_failed
  StrCpy $HadPrevious 0
  IfFileExists "$INSTDIR\native-code.exe" 0 replace_binary
  Delete "$INSTDIR\native-code.previous.exe"
  ClearErrors
  Rename "$INSTDIR\native-code.exe" "$INSTDIR\native-code.previous.exe"
  IfErrors install_failed
  StrCpy $HadPrevious 1
  replace_binary:
  ClearErrors
  Rename "$INSTDIR\native-code.next.exe" "$INSTDIR\native-code.exe"
  IfErrors rollback_binary
  File "@STAGE@\native-install.json"
  File /r "@STAGE@\licenses"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "${APP_REG}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${APP_REG}" "Version" "@VERSION@"
  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayVersion" "@VERSION@"
  WriteRegStr HKCU "${UNINSTALL_REG}" "Publisher" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayIcon" "$INSTDIR\native-code.exe"
  WriteRegStr HKCU "${UNINSTALL_REG}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_REG}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_REG}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_REG}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_REG}" "NoRepair" 1
  CreateShortcut "$SMPROGRAMS\Native Code.lnk" "$INSTDIR\native-code.exe" "" "$INSTDIR\native-code.exe" 0
  CreateShortcut "$DESKTOP\Native Code.lnk" "$INSTDIR\native-code.exe" "" "$INSTDIR\native-code.exe" 0
  Delete "$INSTDIR\native-code.previous.exe"
  Goto install_done
  rollback_binary:
  StrCmp $HadPrevious 1 0 install_failed
  Rename "$INSTDIR\native-code.previous.exe" "$INSTDIR\native-code.exe"
  install_failed:
  Delete "$INSTDIR\native-code.next.exe"
  MessageBox MB_ICONSTOP "Native Code could not be updated. The previous executable was retained. Close other Native Code processes and try again."
  Abort
  install_done:
SectionEnd

Function .onInstFailed
  StrCmp $UpdatePID "" failed_done
  IfFileExists "$INSTDIR\native-code.exe" 0 failed_done
  Exec '"$INSTDIR\native-code.exe"'
  failed_done:
FunctionEnd

Function .onInstSuccess
  StrCmp $UpdatePID "" done
  Exec '"$INSTDIR\native-code.exe"'
  done:
FunctionEnd

Function un.onInit
  StrCpy $DeleteUserData "0"
  ${GetParameters} $R0
  ${GetOptions} $R0 "/DELETEUSERDATA=" $R1
  StrCmp $R1 "" +2
    StrCpy $DeleteUserData "1"
  StrCmp $DeleteUserData "1" done
  IfSilent done
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also remove your Native Code user data (databases, preferences and settings)?$\r$\n$\r$\nChoose No to keep your data for a future install." IDNO done
  StrCpy $DeleteUserData "1"
  done:
FunctionEnd

Section "Uninstall"
  SetShellVarContext current
  Delete "$SMPROGRAMS\Native Code.lnk"
  Delete "$DESKTOP\Native Code.lnk"
  Delete "$INSTDIR\native-code.exe"
  Delete "$INSTDIR\native-code.next.exe"
  Delete "$INSTDIR\native-code.previous.exe"
  Delete "$INSTDIR\native-install.json"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir /r "$INSTDIR\licenses"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${APP_REG}"
  DeleteRegKey HKCU "${UNINSTALL_REG}"
  StrCmp $DeleteUserData "1" 0 keep_data
    RMDir /r "$APPDATA\ai.esagra.nativecode"
  keep_data:
SectionEnd
