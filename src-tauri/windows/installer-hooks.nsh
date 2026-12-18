; NSIS hooks of the Windows installer (bundle.windows.nsis.installerHooks in
; tauri.release.conf.json, next to the flusso-bridge sidecar they are about).
;
; An AI client that talks stdio (e.g. Claude Desktop) starts flusso-bridge.exe from the install
; directory and keeps it running. The installer only checks that the app itself is closed, and
; Windows does not let a running .exe be overwritten, so an in-app update would stop on a
; "cannot write flusso-bridge.exe" error and leave a half-updated install. A running .exe can
; be renamed, though: move it aside before the new one is copied. The running bridge keeps
; working until its client restarts it; the old copy is deleted now if it is not in use,
; otherwise at the next reboot (per-machine installs) or by the next install.

!macro NSIS_HOOK_PREINSTALL
  Delete "$INSTDIR\flusso-bridge.exe.old"
  IfFileExists "$INSTDIR\flusso-bridge.exe" 0 +4
    ClearErrors
    Rename "$INSTDIR\flusso-bridge.exe" "$INSTDIR\flusso-bridge.exe.old"
    Delete /REBOOTOK "$INSTDIR\flusso-bridge.exe.old"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Delete /REBOOTOK "$INSTDIR\flusso-bridge.exe.old"
!macroend
