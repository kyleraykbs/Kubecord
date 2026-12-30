; The installer: for the current user only, so it asks for no administrator.
; Made by bundle.py --installer.
Unicode true
!include FileFunc.nsh
; Started by Kubecord to update itself (/UPDATE): it asks nothing, waits for
; Kubecord to end, and opens it again.
Var Updating
Name "Kubecord"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Kubecord"
InstallDirRegKey HKCU "Software\Kubecord" "Folder"
RequestExecutionLevel user
SetCompressor /SOLID lzma
Icon "kubecord.ico"
UninstallIcon "kubecord.ico"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Kubecord"

Page directory skipIfUpdating
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Function .onInit
  StrCpy $Updating 0
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  IfErrors +3
  StrCpy $Updating 1
  SetAutoClose true
FunctionEnd

Function skipIfUpdating
  StrCmp $Updating 1 0 +2
  Abort
FunctionEnd

; Kubecord takes a moment to end: up to a minute here, then it asks.
Function WaitClosed
  StrCpy $1 0
  again:
  IfFileExists "$INSTDIR\bin\kubecord.exe" 0 done
  ClearErrors
  FileOpen $0 "$INSTDIR\bin\kubecord.exe" a
  IfErrors 0 closed
  IntOp $1 $1 + 1
  IntCmp $1 240 done
  Sleep 250
  Goto again
  closed:
  FileClose $0
  done:
FunctionEnd

; Files in use cannot be replaced.
!macro CheckClosed un
Function ${un}CheckClosed
  again:
  IfFileExists "$INSTDIR\bin\kubecord.exe" 0 done
  ClearErrors
  FileOpen $0 "$INSTDIR\bin\kubecord.exe" a
  IfErrors 0 closed
  MessageBox MB_RETRYCANCEL "Close Kubecord first." /SD IDCANCEL IDRETRY again
  Abort
  closed:
  FileClose $0
  done:
FunctionEnd
!macroend
!insertmacro CheckClosed ""
!insertmacro CheckClosed "un."

; Only the folders Kubecord comes with: the chosen folder may hold more.
!macro RemoveProgram
  RMDir /r "$INSTDIR\bin"
  RMDir /r "$INSTDIR\lib"
  RMDir /r "$INSTDIR\libexec"
  RMDir /r "$INSTDIR\share"
  RMDir /r "$INSTDIR\licenses"
  Delete "$INSTDIR\LICENSE.txt"
!macroend

Section
  StrCmp $Updating 1 0 +2
  Call WaitClosed
  Call CheckClosed
  ; Clears an older version, known by its uninstaller; a folder that
  ; something else made is left alone.
  IfFileExists "$INSTDIR\uninstall.exe" 0 fresh
  !insertmacro RemoveProgram
  fresh:
  SetOutPath "$INSTDIR"
  File /r "${FOLDER}/*"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Kubecord.lnk" "$INSTDIR\bin\kubecord.exe"
  WriteRegStr HKCU "Software\Kubecord" "Folder" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Kubecord"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\bin\kubecord.exe"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1

  StrCmp $Updating 1 webview
  ; Captchas and Activities need WebView2: with Windows 11, and with most
  ; of Windows 10.
  !define WEBVIEW "Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
  ReadRegStr $1 HKLM "SOFTWARE\WOW6432Node\${WEBVIEW}" "pv"
  StrCmp $1 "" 0 webview
  ReadRegStr $1 HKLM "SOFTWARE\${WEBVIEW}" "pv"
  StrCmp $1 "" 0 webview
  ReadRegStr $1 HKCU "Software\${WEBVIEW}" "pv"
  StrCmp $1 "" 0 webview
  MessageBox MB_YESNO|MB_ICONINFORMATION "Kubecord is installed.$\r$\n$\r$\nOne free part from Microsoft, WebView2, is not on this PC. Kubecord runs without it, but cannot show captchas, which Discord may ask for when you log in.$\r$\n$\r$\nDownload it from Microsoft now?" /SD IDNO IDNO webview
  ExecShell "open" "https://go.microsoft.com/fwlink/p/?LinkId=2124703"
  webview:
SectionEnd

Function .onInstSuccess
  StrCmp $Updating 1 open
  IfSilent end
  MessageBox MB_YESNO|MB_ICONQUESTION "Kubecord is installed, and is in the Start menu. Open it now?" IDNO end
  open:
  Exec '"$INSTDIR\bin\kubecord.exe"'
  end:
FunctionEnd

; Asks about the account and settings; silently, they stay.
Section "Uninstall"
  Call un.CheckClosed
  !insertmacro RemoveProgram
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Kubecord.lnk"
  DeleteRegKey HKCU "Software\Kubecord"
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\io.github.kyleraykbs.Kubecord"
  DeleteRegKey HKCU "Software\Classes\CLSID\{5E0B6C0D-7E1C-4C53-9B1F-4B1C0E7D2A91}"
  MessageBox MB_YESNO|MB_ICONQUESTION "Remove your Kubecord login, settings and saved messages from this PC too?$\r$\n$\r$\nChoose No to keep them for the next time you install it." /SD IDNO IDNO keep
  RMDir /r "$APPDATA\kubecord"
  RMDir /r "$LOCALAPPDATA\kubecord"
  keep:
SectionEnd
