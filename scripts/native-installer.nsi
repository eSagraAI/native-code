Unicode True
!include "MUI2.nsh"
!include "FileFunc.nsh"
Name "Native Code"
OutFile "@OUTFILE@"
InstallDir "$LOCALAPPDATA\Programs\Native Code"
InstallDirRegKey HKCU "Software\Native Code" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "@WINDOWS_VERSION@"
VIAddVersionKey "ProductName" "Native Code"
VIAddVersionKey "FileDescription" "Native Code preview installer"
VIAddVersionKey "FileVersion" "@VERSION@"
!define MUI_ICON "@ICON@"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
Var UpdatePID
Var HadPrevious
Function .onInit
  ${GetParameters} $R0
  ${GetOptions} $R0 "/UPDATEPID=" $UpdatePID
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
  WriteRegStr HKCU "Software\Native Code" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NativeCode" "DisplayName" "Native Code"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NativeCode" "DisplayVersion" "@VERSION@"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NativeCode" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  CreateShortcut "$SMPROGRAMS\Native Code.lnk" "$INSTDIR\native-code.exe"
  CreateShortcut "$DESKTOP\Native Code.lnk" "$INSTDIR\native-code.exe"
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
Section "Uninstall"
  Delete "$SMPROGRAMS\Native Code.lnk"
  Delete "$DESKTOP\Native Code.lnk"
  Delete "$INSTDIR\native-code.exe"
  Delete "$INSTDIR\native-install.json"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir /r "$INSTDIR\licenses"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "Software\Native Code"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\NativeCode"
SectionEnd
