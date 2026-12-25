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
}
