; The installer: for the current user only, so it asks for no administrator.
; Made by bundle.py --installer.
Unicode true
Name "Kubecord"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Kubecord"
InstallDirRegKey HKCU "Software\Kubecord" "Folder"
RequestExecutionLevel user
SetCompressor /SOLID lzma
Icon "kubecord.ico"
UninstallIcon "kubecord.ico"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Kubecord"

Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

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
SectionEnd

; Accounts and settings stay, as they would for an update.
Section "Uninstall"
  Call un.CheckClosed
  !insertmacro RemoveProgram
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Kubecord.lnk"
  DeleteRegKey HKCU "Software\Kubecord"
  DeleteRegKey HKCU "${UNINSTALL}"
SectionEnd
