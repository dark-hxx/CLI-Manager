LangString VerbLabel ${LANG_ENGLISH} "Open in ${APP} (GPUI)"
LangString VerbLabel ${LANG_SIMPCHINESE} "在 ${APP} (GPUI) 中打开"
LangString CloseApp ${LANG_ENGLISH} "${APP} is running. Request a normal exit and save the session? Confirm any unsaved files in the app. Nothing will be forced closed."
LangString CloseApp ${LANG_SIMPCHINESE} "${APP} 正在运行。是否请求正常退出并保存会话？如有未保存的文件，请在应用内确认。不会强制结束进程。"
LangString IntegrationError ${LANG_ENGLISH} "A shortcut or Explorer entry could not be created. Unrelated entries have been left unchanged."
LangString IntegrationError ${LANG_SIMPCHINESE} "部分快捷方式或资源管理器菜单无法创建。未覆盖其他程序的同名项。"

; Check the stored target without resolving or following a moved shortcut.
Var LinkPath
Var LinkTarget
Var BusyExe
!macro IntegrationHelpers PREFIX
Function ${PREFIX}ReadTarget
  StrCpy $LinkTarget ""
  System::Call 'kernel32::GetFileAttributesW(w "$LinkPath")i.r0'
  IntOp $0 $0 & 0x410
  IntCmp $0 0 +1 done done
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  StrCmp $0 0 done
  ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
  StrCmp $1 0 release
  ${IPersistFile::Load} $1 '("$LinkPath",0).r2'
  ${If} $2 == 0
    ${IShellLink::GetPath} $0 '(.r3,${NSIS_MAX_STRLEN},0,4).r2'
    StrCmp $2 0 0 +2
    StrCpy $LinkTarget $3
  ${EndIf}
  ${IUnknown::Release} $1 ""
  release:
  ${IUnknown::Release} $0 ""
  done:
FunctionEnd

; Ask only visible top-level windows belonging to this exact executable.
; Request a snapshot-preserving maintenance exit first. Never kill the app.
Function ${PREFIX}RequestClose
  StrCpy $0 0
  loop:
  ; GPUI also owns IME and input-indicator windows. Both messages must reach
  ; the actual GPUI frame: maintenance handshake first, then normal WM_CLOSE.
  System::Call 'user32::FindWindowExW(p 0,p r0,w "Zed::Window",p 0)p.r0'
  StrCmp $0 0 done
  System::Call 'user32::IsWindowVisible(p r0)i.r1'
  StrCmp $1 0 loop
  System::Call 'user32::GetWindowThreadProcessId(p r0,*i .r1)i.r2'
  StrCmp $2 0 loop
  System::Call 'kernel32::OpenProcess(i 0x1000,i 0,i r1)p.r2'
  StrCmp $2 0 loop
  System::Call 'kernel32::QueryFullProcessImageNameW(p r2,i 0,w .r3,*i ${NSIS_MAX_STRLEN})i.r4'
  System::Call 'kernel32::CloseHandle(p r2)'
  StrCmp $4 0 loop
  StrCmp $3 "$BusyExe" 0 loop
  System::Call 'user32::GetWindowThreadProcessId(p r0,*i .r2)i.r3'
  StrCmp $1 $2 0 loop
  System::Call 'user32::SendMessageTimeoutW(p r0,i 32845,p 0,p 0,i 2,i 3000,*i .r4)i.r5'
  ; Older versions do not acknowledge the handshake; their normal close still works.
  System::Call 'user32::PostMessageW(p r0,i ${WM_CLOSE},p 0,p 0)'
  done:
FunctionEnd

Function ${PREFIX}EnsureClosed
  StrCpy $BusyExe "$INSTDIR\${EXE_NAME}"
  Call ${PREFIX}CheckBusy
FunctionEnd

Function ${PREFIX}CheckBusy
  IfFileExists "$BusyExe" 0 ready
  StrCpy $5 -1
  retry:
  System::Call 'kernel32::CreateFileW(w "$BusyExe",i 0x40000000,i 7,p 0,i 3,i 0x200000,p 0)p.r0'
  StrCmp $0 -1 busy
  System::Call 'kernel32::CloseHandle(p r0)'
  ready:
  ClearErrors
  Return
  busy:
  IfSilent stop
  StrCmp $Passive 1 stop
  StrCmp $5 -1 ask
  IntCmp $5 0 manual manual
  Sleep 150
  IntOp $5 $5 - 1
  Goto retry
  ask:
  MessageBox MB_ICONQUESTION|MB_OKCANCEL "$(CloseApp)" IDCANCEL stop
  Call ${PREFIX}RequestClose
  StrCpy $5 35
  Goto retry
  manual:
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(Busy)" IDRETRY retry
  stop:
  SetErrorLevel 2
  Abort
FunctionEnd
!macroend
!insertmacro IntegrationHelpers ""
!insertmacro IntegrationHelpers "un."

Function CreateLink
  StrCmp $NoLinks 1 done
  StrCmp $Update 1 done
  System::Call 'kernel32::GetFileAttributesW(w "$LinkPath")i.r0 ?e'
  Pop $1
  ${If} $0 == -1
    ; Only ERROR_FILE_NOT_FOUND permits creation, not a broken link or denied access.
    StrCmp $1 2 create failed
  ${EndIf}
  Call ReadTarget
  StrCmp $LinkTarget "$INSTDIR\${EXE_NAME}" done failed
  create:
  ClearErrors
  CreateShortcut "$LinkPath" "$INSTDIR\${EXE_NAME}"
  IfErrors failed done
  failed:
  MessageBox MB_ICONEXCLAMATION|MB_OK "$(IntegrationError)" /SD IDOK
  done:
FunctionEnd

Function DesktopLink
  StrCpy $LinkPath "${DESK}"
  Call CreateLink
FunctionEnd

!macro ExplorerEntry KEY ARG
  StrCpy $1 '"$INSTDIR\${EXE_NAME}" --open-terminal "${ARG}\."'
  ReadRegStr $0 HKCU "${KEY}\command" ""
  ${If} $0 != $1
    StrCmp $0 "" 0 failed
    ; Do not repurpose an existing verb owned by another program.
    EnumRegKey $2 HKCU "${KEY}" 0
    StrCmp $2 "" 0 failed
    ClearErrors
    EnumRegValue $2 HKCU "${KEY}" 0
    IfErrors +2
    Goto failed
  ${EndIf}
  ClearErrors
  WriteRegStr HKCU "${KEY}" "" "$(VerbLabel)"
  WriteRegStr HKCU "${KEY}" "Icon" '"$INSTDIR\${EXE_NAME}"'
  WriteRegStr HKCU "${KEY}\command" "" "$1"
  IfErrors failed
!macroend

!macro RemoveEntry KEY ARG
  ReadRegStr $0 HKCU "${KEY}\command" ""
  ${If} $0 == '"$INSTDIR\${EXE_NAME}" --open-terminal "${ARG}\."'
    DeleteRegValue HKCU "${KEY}\command" ""
    DeleteRegKey /ifempty HKCU "${KEY}\command"
    DeleteRegValue HKCU "${KEY}" ""
    DeleteRegValue HKCU "${KEY}" "Icon"
    DeleteRegKey /ifempty HKCU "${KEY}"
  ${EndIf}
!macroend

Function RegisterIntegration
  ${If} $NoLinks != 1
  ${AndIf} $Update != 1
    ClearErrors
    CreateDirectory "${LINK_DIR}"
    IfErrors failed
    System::Call 'kernel32::GetFileAttributesW(w "${LINK_DIR}") i.r0'
    IntOp $0 $0 & 0x410
    IntCmp $0 16 +1 failed failed
    StrCpy $LinkPath "${LINK}"
    Call CreateLink
  ${EndIf}
  !insertmacro ExplorerEntry "${VERB}\shell\${INSTALL_ID}" "%1"
  !insertmacro ExplorerEntry "${VERB}\Background\shell\${INSTALL_ID}" "%V"
  ${If} $LegacyDir == $INSTDIR
    !insertmacro RemoveEntry "${VERB}\shell\${LEGACY_INSTALL_ID}" "%1"
    !insertmacro RemoveEntry "${VERB}\Background\shell\${LEGACY_INSTALL_ID}" "%V"
  ${EndIf}
  ${If} $SharedDir == $INSTDIR
    !insertmacro RemoveEntry "${VERB}\shell\${APP}" "%1"
    !insertmacro RemoveEntry "${VERB}\Background\shell\${APP}" "%V"
  ${EndIf}
  System::Call 'shell32::SHChangeNotify(i 0x08000000,i 0,p 0,p 0)'
  Return
  failed:
  MessageBox MB_ICONEXCLAMATION|MB_OK "$(IntegrationError)" /SD IDOK
FunctionEnd

Function un.RemoveIntegration
  StrCmp $Update 1 done
  System::Call 'kernel32::GetFileAttributesW(w "${LINK_DIR}") i.r0'
  IntOp $0 $0 & 0x410
  ${If} $0 == 16
    StrCpy $LinkPath "${LINK}"
    Call un.ReadTarget
    ${If} $LinkTarget == "$INSTDIR\${EXE_NAME}"
      Delete "$LinkPath"
      RMDir "${LINK_DIR}"
    ${EndIf}
  ${EndIf}
  StrCpy $LinkPath "${DESK}"
  Call un.ReadTarget
  StrCmp $LinkTarget "$INSTDIR\${EXE_NAME}" 0 +2
  Delete "$LinkPath"
  !insertmacro RemoveEntry "${VERB}\shell\${INSTALL_ID}" "%1"
  !insertmacro RemoveEntry "${VERB}\Background\shell\${INSTALL_ID}" "%V"
  System::Call 'shell32::SHChangeNotify(i 0x08000000,i 0,p 0,p 0)'
  done:
FunctionEnd
