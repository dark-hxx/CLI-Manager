Unicode true
RequestExecutionLevel user
ManifestDPIAware true
!ifdef DEV
  SetCompressor /SOLID zlib
!else
  SetCompressor /SOLID lzma
!endif
!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"

!ifdef DEV
  !define APP "FarDock Dev"
!else
  !define APP "FarDock"
!endif
!define REGKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"
!define MARKER ".fardock-install-data"
Var ExistingDir
!define LINK "$SMPROGRAMS\${APP}.lnk"
!define MUI_ICON "..\assets\fardock.ico"
!define MUI_UNICON "..\assets\fardock.ico"
Name "${APP} ${VERSION}"
InstallDir ""
OutFile "${OUTPUT}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "FileDescription" "${APP} Setup"
VIAddVersionKey "LegalCopyright" "FarDock contributors"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

LangString Unsupported ${LANG_ENGLISH} "This package requires 64-bit Windows."
LangString Unsupported ${LANG_SIMPCHINESE} "此安装包需要 64 位 Windows。"
LangString Conflict ${LANG_ENGLISH} "The installation location or shortcut is not owned by this installation. No files were changed."
LangString Conflict ${LANG_SIMPCHINESE} "安装目录或快捷方式不属于当前安装，未更改文件。"
LangString Busy ${LANG_ENGLISH} "Cannot replace FarDock. Close the running application and try again."
LangString Busy ${LANG_SIMPCHINESE} "无法更新 FarDock 文件，请退出应用后重试。"

LangString RemoveData ${LANG_ENGLISH} "Also delete $INSTDIR\data, including settings, index and recovery backups? This cannot be undone. Choose No to keep them."
LangString RemoveData ${LANG_SIMPCHINESE} "同时删除 $INSTDIR\data 中的设置、索引和恢复备份吗？删除后无法撤销。选择「否」保留数据。"
LangString Kept ${LANG_ENGLISH} "Some data was retained. Check $INSTDIR\data for links or locked files."
LangString Kept ${LANG_SIMPCHINESE} "部分数据已保留，请检查 $INSTDIR\data 中的链接或占用文件。"

Function SelectDrive
  StrCpy $0 $WINDIR 3
  StrCmp $9 $0 skip
  StrCpy $INSTDIR "$9${APP}"
  Push "StopGetDrives"
  Return
  skip:
  Push ""
FunctionEnd

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP|MB_OK "$(Unsupported)" /SD IDOK
    Abort
  ${EndIf}
  SetRegView 64
  ReadRegStr $ExistingDir HKCU "${REGKEY}" "InstallLocation"
  StrCmp $ExistingDir "" fresh
  StrCpy $INSTDIR $ExistingDir
  Goto done
  fresh:
  StrCmp $INSTDIR "" 0 done
  ${GetDrives} "HDD" SelectDrive
  StrCmp $INSTDIR "" 0 done
  StrCpy $0 $WINDIR 3
  StrCpy $INSTDIR "$0${APP}"
  done:
FunctionEnd

Section
  ; Recheck after directory selection, including silent and /D installs.
  StrCmp $ExistingDir "" fresh
  StrCmp $ExistingDir $INSTDIR checked conflict
  fresh:
  IfFileExists "${LINK}" conflict
  IfFileExists "$INSTDIR\fardock.exe" conflict
  IfFileExists "$INSTDIR\uninstall.exe" conflict
  IfFileExists "$INSTDIR\THIRD-PARTY-NOTICES.txt" conflict
  checked:
  CreateDirectory "$INSTDIR"
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR") i.r0'
  IntOp $0 $0 & 0x400
  IntCmp $0 0 +1 conflict conflict
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\data") i.r0'
  IntCmp $0 -1 newdata
  IntOp $0 $0 & 0x400
  IntCmp $0 0 +1 conflict conflict
  ClearErrors
  FileOpen $1 "$INSTDIR\data\${MARKER}" r
  IfErrors conflict
  FileRead $1 $0
  FileClose $1
  StrCmp $0 "${APP}" ready conflict
  newdata:
  ClearErrors
  CreateDirectory "$INSTDIR\data"
  FileOpen $1 "$INSTDIR\data\${MARKER}" w
  IfErrors conflict
  FileWrite $1 "${APP}"
  FileClose $1
  Goto ready
  conflict:
  MessageBox MB_ICONSTOP|MB_OK "$(Conflict)" /SD IDOK
  Abort
  ready:
  SetOutPath "$INSTDIR"
  SetOverwrite on
  IfFileExists "$INSTDIR\fardock.exe" 0 install
  ClearErrors
  FileOpen $1 "$INSTDIR\fardock.exe" a
  ${If} ${Errors}
    MessageBox MB_ICONSTOP|MB_OK "$(Busy)" /SD IDOK
    Abort
  ${EndIf}
  FileClose $1
  install:
  File /oname=fardock.exe "${EXE}"
  File /oname=THIRD-PARTY-NOTICES.txt "${NOTICES}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "${LINK}" "$INSTDIR\fardock.exe"
  WriteRegStr HKCU "${REGKEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${REGKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${REGKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${REGKEY}" "DisplayIcon" "$INSTDIR\fardock.exe"
  WriteRegStr HKCU "${REGKEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${REGKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${REGKEY}" "NoRepair" 1
SectionEnd

; Do not descend into junctions or symbolic links.
Function un.RemoveDataTree
  Exch $0
  Push $1
  Push $2
  Push $3
  System::Call 'kernel32::GetFileAttributesW(w r0) i.r3'
  IntOp $3 $3 & 0x400
  IntCmp $3 0 +1 done done
  FindFirst $1 $2 "$0\*.*"
  loop:
    StrCmp $2 "" close
    StrCmp $2 "." next
    StrCmp $2 ".." next
    StrLen $3 "$0\$2"
    IntCmp $3 1000 next +1 next
    System::Call 'kernel32::GetFileAttributesW(w "$0\$2") i.r3'
    IntOp $3 $3 & 0x410
    IntCmp $3 0 file
    IntCmp $3 16 directory next next
    file:
    Delete "$0\$2"
    Goto next
    directory:
    Push "$0\$2"
    Call un.RemoveDataTree
    next:
    FindNext $1 $2
    Goto loop
  close:
  FindClose $1
  RMDir "$0"
  done:
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd

Section "Uninstall"
  SetRegView 64
  ReadRegStr $0 HKCU "${REGKEY}" "InstallLocation"
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR") i.r1'
  IntOp $1 $1 & 0x400
  ${If} $0 != "$INSTDIR"
  ${OrIf} $1 != 0
  ${OrIf} $0 == ""
    MessageBox MB_ICONSTOP|MB_OK "$(Conflict)" /SD IDOK
    Abort
  ${EndIf}
  ClearErrors
  Delete "$INSTDIR\fardock.exe"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP|MB_OK "$(Busy)" /SD IDOK
    Abort
  ${EndIf}
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\data") i.r0'
  IntOp $0 $0 & 0x400
  IntCmp $0 0 +1 keep keep
  ClearErrors
  FileOpen $1 "$INSTDIR\data\${MARKER}" r
  IfErrors keep
  FileRead $1 $0
  FileClose $1
  StrCmp $0 "${APP}" 0 keep
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$(RemoveData)" /SD IDNO IDNO keep
  Push "$INSTDIR\data"
  Call un.RemoveDataTree
  IfFileExists "$INSTDIR\data\*.*" 0 keep
  MessageBox MB_OK|MB_ICONEXCLAMATION "$(Kept)" /SD IDOK
  keep:
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\uninstall.exe"
  Delete "${LINK}"
  DeleteRegKey HKCU "${REGKEY}"
  ; Unknown files outside data always remain.
  RMDir "$INSTDIR"
SectionEnd
