; Build with tools/installer.ps1. The source directory contains only the validated ZIP payload.
Unicode true
RequestExecutionLevel user
ManifestDPIAware true
SetCompressor /SOLID lzma
CRCCheck force
!include "MUI2.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"
!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustMeeter"
!define DEST "$LOCALAPPDATA\Programs\RustMeeter"
!define LEGACY "$LOCALAPPDATA\Programs\Ondes"
!define MENU "$SMPROGRAMS\RustMeeter"

Name "RustMeeter"
OutFile "RustMeeter-${VERSION}-windows-x64-setup.exe"
InstallDir "${DEST}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1036 "ProductName" "RustMeeter"
VIAddVersionKey /LANG=1036 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1036 "FileDescription" "Installation de RustMeeter pour Windows x64"
VIAddVersionKey /LANG=1036 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1036 "LegalCopyright" "RustMeeter"
BrandingText "RustMeeter ${VERSION}   ·   Windows x64"
ShowInstDetails nevershow
ShowUninstDetails nevershow

!define MUI_ICON "RustMeeter.ico"
!define MUI_UNICON "RustMeeter.ico"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "Installer RustMeeter ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "La console sera installée pour votre compte dans ce dossier.$\r$\n$\r$\n$INSTDIR$\r$\n$\r$\nVos profils, vos réglages et votre choix de démarrage avec Windows seront conservés. Le pilote audio SAR s’installe séparément.$\r$\n$\r$\nAvant de continuer, choisissez « Quitter RustMeeter » dans la zone de notification si le mixeur est ouvert."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "RustMeeter est installé"
!define MUI_FINISHPAGE_TEXT "Ouvrez RustMeeter dans le menu Démarrer. Les options de lancement se trouvent dans Paramètres → Démarrage.$\r$\n$\r$\nLe guide et les licences sont disponibles dans le dossier du programme."
!insertmacro MUI_PAGE_FINISH
!define MUI_UNCONFIRMPAGE_TEXT_TOP "Supprimer RustMeeter de votre compte ? Votre session, vos profils, vos réglages et les raccourcis de démarrage personnalisés seront conservés. Pour retirer le lancement automatique, désactivez-le dans RustMeeter avant de désinstaller."
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "French"

Function .onInit
    SetShellVarContext current
    StrCpy $INSTDIR "${DEST}"
    ; Session files live next to the program. Never move an existing installation
    ; or accept an arbitrary destination from the registry.
    ReadRegStr $0 HKCU "${ARP}" "InstallLocation"
    ${If} $0 == "${LEGACY}"
        StrCpy $INSTDIR "${LEGACY}"
    ${ElseIf} $0 == ""
        ; A previous uninstall may have deliberately left the user's profile.
        ${IfNot} ${FileExists} "${DEST}\RustMeeter.exe"
        ${AndIfNot} ${FileExists} "${DEST}\*.json"
            ${If} ${FileExists} "${LEGACY}\RustMeeter.exe"
            ${OrIf} ${FileExists} "${LEGACY}\Session.json"
            ${OrIf} ${FileExists} "${LEGACY}\Profils.json"
            ${OrIf} ${FileExists} "${LEGACY}\Patou.json"
            ${OrIf} ${FileExists} "${LEGACY}\Preferences.json"
            ${OrIf} ${FileExists} "${LEGACY}\Disposition.json"
            ${OrIf} ${FileExists} "${LEGACY}\IconesApplications.json"
            ${OrIf} ${FileExists} "${LEGACY}\RoutagesEnAttente.json"
            ${OrIf} ${FileExists} "${LEGACY}\RepliWindows.json"
                StrCpy $INSTDIR "${LEGACY}"
            ${EndIf}
        ${EndIf}
    ${EndIf}
    ${IfNot} ${RunningX64}
        MessageBox MB_OK|MB_ICONSTOP "RustMeeter nécessite Windows x64." /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}
FunctionEnd

Function un.onInit
    SetShellVarContext current
    ReadRegStr $0 HKCU "${ARP}" "InstallLocation"
    ${If} $INSTDIR != "${DEST}"
    ${AndIf} $INSTDIR != "${LEGACY}"
        StrCpy $0 ""
    ${EndIf}
    ${If} $0 != $INSTDIR
        MessageBox MB_OK|MB_ICONSTOP "Dossier de RustMeeter introuvable pour ce compte." /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}
FunctionEnd

; A running console owns this mutex. Keep the handle until setup exits to avoid
; launching a second console during file replacement. Never stop an active mix.
!macro RequireClosed
    System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\RustMeeter.Console.1") p .r0 ?e'
    Pop $1
    ${If} $0 = 0
    ${OrIf} $1 = 183
        MessageBox MB_OK|MB_ICONEXCLAMATION "RustMeeter est en cours d’utilisation. Enregistrez le mix et choisissez « Quitter RustMeeter » dans la zone de notification, puis relancez cette opération." /SD IDOK
        SetErrorLevel 32
        Abort
    ${EndIf}
!macroend

Section "RustMeeter"
    !insertmacro RequireClosed
    ClearErrors
    SetOutPath "$INSTDIR"
    IfErrors error
    ; Extract the new image next to the destination and atomically replace it.
    ; Existing personal files, including customized Patou.json, are not upgraded.
    GetTempFileName $2 "$INSTDIR"
    IfErrors error
    SetOverwrite on
    File /oname=$2 "payload\RustMeeter.exe"
    IfErrors error
    System::Call 'kernel32::MoveFileExW(w r2, w "$INSTDIR\RustMeeter.exe", i 9) i .r0'
    ${If} $0 = 0
        Delete "$2"
        Goto error
    ${EndIf}
    SetOverwrite off
    File "payload\Patou.json"
    SetOverwrite on
    IfFileExists "$INSTDIR\Patou.json" +2 0
        Goto error
    File "payload\Guide.md"
    File "payload\SECURITY.md"
    File "payload\PRIVACY.md"
    File "payload\LICENCE-APPLICATION.txt"
    File "payload\LICENCE-SAR.txt"
    File "payload\LICENCES-TIERS.txt"
    IfErrors error
    SetOutPath "$INSTDIR\docs"
    File "payload\docs\console.png"
    SetOutPath "$INSTDIR"
    WriteUninstaller "$INSTDIR\Uninstall-RustMeeter.exe"
    ; A pre-existing shortcut of the same name belongs to the user.
    ${IfNot} ${FileExists} "${MENU}\RustMeeter.lnk"
        CreateDirectory "${MENU}"
        CreateShortcut "${MENU}\RustMeeter.lnk" "$INSTDIR\RustMeeter.exe" "" "$INSTDIR\RustMeeter.exe" 0
        IfErrors error
        WriteRegDWORD HKCU "${ARP}" "MenuShortcut" 1
    ${EndIf}
    WriteRegStr HKCU "${ARP}" "DisplayName" "RustMeeter"
    WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${ARP}" "DisplayIcon" "$INSTDIR\RustMeeter.exe"
    WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\Uninstall-RustMeeter.exe"'
    WriteRegStr HKCU "${ARP}" "QuietUninstallString" '"$INSTDIR\Uninstall-RustMeeter.exe" /S'
    WriteRegDWORD HKCU "${ARP}" "NoModify" 1
    WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
    WriteRegDWORD HKCU "${ARP}" "EstimatedSize" ${SIZE_KB}
    IfErrors error
    Goto done
error:
    MessageBox MB_OK|MB_ICONSTOP "Installation incomplète. Vérifiez que le mixeur est fermé et que le dossier est accessible, puis réessayez." /SD IDOK
    SetErrorLevel 1
    Abort
done:
SectionEnd

Section "Uninstall"
    !insertmacro RequireClosed
    Delete "$INSTDIR\RustMeeter.exe"
    ${If} ${FileExists} "$INSTDIR\RustMeeter.exe"
        MessageBox MB_OK|MB_ICONSTOP "Impossible de retirer RustMeeter. Fermez le programme et réessayez." /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}
    ; Only remove named program files. Leave all JSON, backups, user shortcuts,
    ; the Startup folder and any unrelated files completely untouched.
    Delete "$INSTDIR\Guide.md"
    Delete "$INSTDIR\SECURITY.md"
    Delete "$INSTDIR\PRIVACY.md"
    Delete "$INSTDIR\LICENCE-APPLICATION.txt"
    Delete "$INSTDIR\LICENCE-SAR.txt"
    Delete "$INSTDIR\LICENCES-TIERS.txt"
    Delete "$INSTDIR\docs\console.png"
    RMDir "$INSTDIR\docs"
    ReadRegDWORD $0 HKCU "${ARP}" "MenuShortcut"
    ${If} $0 = 1
        Delete "${MENU}\RustMeeter.lnk"
        RMDir "${MENU}"
    ${EndIf}
    DeleteRegKey HKCU "${ARP}"
    Delete "$INSTDIR\Uninstall-RustMeeter.exe"
    RMDir "$INSTDIR"
SectionEnd
