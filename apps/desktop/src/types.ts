export interface Config {
  folder: string;
  max_active: number;
  connections: number;
  speed_limit: number;
  category_folders: boolean;
  resume_on_start: boolean;
  close_to_tray: boolean;
  notifications: boolean;
  start_with_windows: boolean;
  language: string;
  proxy: string;
  confirm_downloads: boolean;
  clipboard_watch: boolean;
  keep_awake: boolean;
  schedule_enabled: boolean;
  schedule_from: number;
  schedule_to: number;
  schedule_limit: number;
  scan_downloads: boolean;
  auto_extract: boolean;
  floating_box: boolean;
}
