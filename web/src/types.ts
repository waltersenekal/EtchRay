export interface JobSummary {
  id: string;
  name: string;
  state: JobState;
  progress: number;
  elapsed_s: number;
  duration_s: number;
  remaining_s: number;
  preview: string | null;
  created_at: string;
}

export type JobState =
  | "queued"
  | "awaiting_load"
  | "preparing"
  | "running"
  | "paused"
  | "done"
  | "failed"
  | "cancelled";

export type MachineState =
  | "offline"
  | "connecting"
  | "idle"
  | "occupied"
  | "awaiting_load"
  | "preparing"
  | "running"
  | "paused"
  | "awaiting_unload"
  | "error";

export interface ImportDevice {
  name: string;
  supported: boolean;
  reason: string | null;
  needs: string[];
  notes: string[];
  draft: MachineConfig;
}

export interface McpToolInfo {
  name: string;
  description: string;
  category: string;
  requires_machine: boolean;
  enabled: boolean;
  available: boolean;
}

export interface Settings {
  http: boolean;
  https: boolean;
  http_port: number;
  https_port: number;
  hostname: string;
  urls: string[];
  certificate: { subject: string; sans: string[]; not_after: string } | null;
  upstream: string;
  mcp: {
    enabled: boolean;
    allow_machine: boolean;
    path: string;
    tools: McpToolInfo[];
  };
}

export interface MachineConfig {
  id: string;
  name: string;
  driver: "grbl" | "ruida" | "galvo" | "k40" | "moshi" | "newly" | "lp2";
  bed: [number, number];
  max_queue: number;
  start_authority: "any" | "local" | "button";
  auto_connect: boolean;
  serial_port: string;
  baud: number;
  dtr: boolean;
  grbl_dialect: "Grbl" | "GrblM3" | "Smoothieware" | "Marlin" | "Custom";
  grbl_s_max: number;
  start_gcode: string;
  end_gcode: string;
  air_m7: boolean;
  grbl_custom: {
    start: string;
    end: string;
    laser_on: string;
    laser_off: string;
    inline_power: boolean;
    home: string;
    air_on: string;
    air_off: string;
  };
  ip: string;
  ruida_model: string;
  ruida_usb: boolean;
  galvo_source: "fiber" | "co2" | "uv";
  galvo_lens: number;
  galvo_flip_x: boolean;
  galvo_flip_y: boolean;
  galvo_swap_xy: boolean;
  moshi_flip_x: boolean;
  moshi_flip_y: boolean;
  moshi_swap_xy: boolean;
  k40_m3: boolean;
  k40_pwm: boolean;
  k40_power_scale: number;
  newly: {
    max_power: number;
    max_pulse_power: number;
    pwm_enabled: boolean;
    pwm_frequency: number;
    cut_dc: number;
    move_dc: number;
    moving_speed: number;
    flip_x: boolean;
    flip_y: boolean;
    swap_xy: boolean;
  };
  lp2_roller: boolean;
  origin: "TopLeft" | "TopRight" | "BottomLeft" | "BottomRight";
  rapid_speed: number;
}

export interface MachineSnapshot {
  id: string;
  name: string;
  config: MachineConfig;
  driver: string;
  driver_label: string;
  connection: string;
  state: MachineState;
  connected: boolean;
  bed: [number, number];
  x: number;
  y: number;
  machine_state: string;
  message: string;
  service_lock: string | null;
  start_authority: string;
  end_reported: boolean;
  max_queue: number;
  current: JobSummary | null;
  queue: JobSummary[];
  recent: JobSummary[];
}

export interface ServerInfo {
  version: string;
  uptime_s: number;
  bind: string;
  public_url: string | null;
  now: string;
}

export interface FarmSnapshot {
  server: ServerInfo;
  machines: MachineSnapshot[];
}

export interface JobDetail extends JobSummary {
  machine_id: string;
  paths: [number, number][][];
  started_at: string | null;
  finished_at: string | null;
}

