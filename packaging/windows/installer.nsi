; The Windows installer. `cargo xtask windows` passes VERSION, NUMBER, APP (folder with the program) and OUT,
; and for a signed one SIGN: the command that signs the uninstaller before it is packed.
Unicode true
!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"
!include "Sections.nsh"

!define NAME "Mcaster1PodBooth"
!define SITE "https://mcaster1.com/mcaster1podbooth/"
!define DEFENDER "SOFTWARE\Microsoft\Windows Defender\Windows Defender Exploit Guard\Controlled Folder Access"
!define POWERSHELL "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"

Name "${NAME} ${VERSION}"
OutFile "${OUT}"
InstallDir "$PROGRAMFILES64\${NAME}"
InstallDirRegKey HKLM "Software\${NAME}" "Folder"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
BrandingText "${NAME} ${VERSION}"
!ifdef SIGN
    !uninstfinalize '${SIGN} "%1"' = 0
!endif

VIProductVersion "${NUMBER}.0"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "${NAME} installer"
VIAddVersionKey "CompanyName" "Mcaster1"
VIAddVersionKey "LegalCopyright" "Copyright 2026 David St. John. GPL-3.0-or-later."

!define MUI_ICON "app.ico"
!define MUI_UNICON "app.ico"
!define MUI_ABORTWARNING
; Through Explorer, so that it runs as the user and not with the rights of the installer.
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION RunAsUser
!define MUI_FINISHPAGE_LINK "Website and updates"
!define MUI_FINISHPAGE_LINK_LOCATION "${SITE}"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${APP}\LICENSE.txt"
!define MUI_PAGE_CUSTOMFUNCTION_PRE OnlyIfThereIsAChoice
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var Protected

Function .onInit
    ${IfNot} ${RunningX64}
        MessageBox MB_ICONSTOP "${NAME} needs 64-bit Windows." /SD IDOK
        Abort
    ${EndIf}
    SetRegView 64
    Call LookForProtection
FunctionEnd

Function un.onInit
    SetRegView 64
FunctionEnd

Section "${NAME}" PROGRAM
    SectionIn RO
    SetShellVarContext all
    SetOutPath "$INSTDIR"
    File /r "${APP}\*.*"
    WriteUninstaller "$INSTDIR\Uninstall.exe"

    ; Only these two can be written by everyone who works here, never the folder with the program: whoever can change that one
    ; could put another program in its place. In Settings each user can only open their own folder.
    CreateDirectory "$INSTDIR\Shows"
    nsExec::ExecToLog `"$WINDIR\Sysnative\icacls.exe" "$INSTDIR\Shows" /grant "*S-1-5-32-545:(OI)(CI)M"`
    Pop $0
    CreateDirectory "$INSTDIR\Settings"
    nsExec::ExecToLog `"$WINDIR\Sysnative\icacls.exe" "$INSTDIR\Settings" /inheritance:r /grant "*S-1-5-32-544:(OI)(CI)F" "*S-1-5-18:(OI)(CI)F" "*S-1-5-32-545:(RX,AD)" "*S-1-3-0:(OI)(CI)(IO)F"`
    Pop $1
    ${If} $0 != 0
    ${OrIf} $1 != 0
        DetailPrint "The folders for shows and settings could not be opened for all users ($0, $1)."
    ${EndIf}
    CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${NAME}.exe"

    WriteRegStr HKLM "Software\${NAME}" "Folder" "$INSTDIR"
    WriteRegStr HKLM "${UNINSTALL}" "DisplayName" "${NAME}"
    WriteRegStr HKLM "${UNINSTALL}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKLM "${UNINSTALL}" "DisplayIcon" "$INSTDIR\${NAME}.exe"
    WriteRegStr HKLM "${UNINSTALL}" "Publisher" "Mcaster1"
    WriteRegStr HKLM "${UNINSTALL}" "URLInfoAbout" "${SITE}"
    WriteRegStr HKLM "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKLM "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
    WriteRegDWORD HKLM "${UNINSTALL}" "NoModify" 1
    WriteRegDWORD HKLM "${UNINSTALL}" "NoRepair" 1
    ${GetSize} "$INSTDIR" "/S=0K /G=0" $0 $1 $2
    WriteRegDWORD HKLM "${UNINSTALL}" "EstimatedSize" $0
SectionEnd

Section /o "Allow in protected folders" ALLOW
    DetailPrint "Allowing ${NAME} in folders that Windows protects against ransomware"
    nsExec::ExecToLog `"${POWERSHELL}" -NoProfile -NonInteractive -Command "Add-MpPreference -ControlledFolderAccessAllowedApplications '$INSTDIR\${NAME}.exe' -ErrorAction Stop"`
    Pop $0
    ${If} $0 == 0
        WriteRegDWORD HKLM "Software\${NAME}" "AllowedInProtectedFolders" 1
    ${Else}
        MessageBox MB_ICONINFORMATION "Windows did not accept the permission for protected folders. ${NAME} works without it, as long as your shows are not in a protected folder." /SD IDOK
    ${EndIf}
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
    !insertmacro MUI_DESCRIPTION_TEXT ${PROGRAM} "The program, and its folders for shows and settings."
    !insertmacro MUI_DESCRIPTION_TEXT ${ALLOW} "Ransomware protection is on here. This lets ${NAME} write to protected folders such as Documents, Music and Videos. You only need it to keep shows there. Uninstalling takes it back."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

; Without the protection there is nothing to allow. An installation without windows only allows it with /ALLOW.
Function LookForProtection
    ReadRegDWORD $0 HKLM "${DEFENDER}" "EnableControlledFolderAccess"
    StrCpy $Protected $0
    ${If} $Protected != 1
        SectionSetText ${ALLOW} ""
        Return
    ${EndIf}
    ${GetParameters} $1
    ClearErrors
    ${GetOptions} $1 "/ALLOW" $2
    ${IfNot} ${Errors}
        !insertmacro SelectSection ${ALLOW}
    ${EndIf}
FunctionEnd

Function OnlyIfThereIsAChoice
    ${If} $Protected != 1
        Abort
    ${EndIf}
FunctionEnd

Function RunAsUser
    Exec '"$WINDIR\explorer.exe" "$INSTDIR\${NAME}.exe"'
FunctionEnd

Section "Uninstall"
    SetShellVarContext all
    ReadRegDWORD $0 HKLM "Software\${NAME}" "AllowedInProtectedFolders"
    ${If} $0 == 1
        nsExec::ExecToLog `"${POWERSHELL}" -NoProfile -NonInteractive -Command "Remove-MpPreference -ControlledFolderAccessAllowedApplications '$INSTDIR\${NAME}.exe'"`
        Pop $0
    ${EndIf}
    Delete "$SMPROGRAMS\${NAME}.lnk"
    ; By name: Shows and Settings stay, and the folder may be one the user chose and keeps other things in.
    Delete "$INSTDIR\${NAME}.exe"
    Delete "$INSTDIR\LICENSE.txt"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKLM "${UNINSTALL}"
    DeleteRegKey HKLM "Software\${NAME}"
SectionEnd
