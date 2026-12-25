!macro NSIS_HOOK_POSTUNINSTALL
  DeleteRegKey HKCU "Software\Google\Chrome\NativeMessagingHosts\com.mrxwr.downloadmanager"
  DeleteRegKey HKCU "Software\Microsoft\Edge\NativeMessagingHosts\com.mrxwr.downloadmanager"
  DeleteRegKey HKCU "Software\Mozilla\NativeMessagingHosts\com.mrxwr.downloadmanager"
!macroend
