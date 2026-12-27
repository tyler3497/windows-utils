import type { AudioDevice } from "../types";

interface DevicePickerProps {
  id: string;
  value: string | null;
  devices: AudioDevice[];
  allowEmpty?: boolean;
  onChange: (deviceId: string | null) => void;
}

export function DevicePicker({
  id,
  value,
  devices,
  allowEmpty = true,
  onChange,
}: DevicePickerProps) {
  const missing = Boolean(value) && !devices.some((device) => device.id === value);

  return (
    <select
      id={id}
      value={value ?? ""}
      onChange={(event) => onChange(event.target.value.length === 0 ? null : event.target.value)}
    >
      {allowEmpty ? <option value="">Not configured</option> : null}
      {missing && value ? (
        <option value={value}>Disconnected device ({value})</option>
      ) : null}
      {devices.map((device) => (
        <option key={device.id} value={device.id}>
          {device.name}
          {device.isDefault ? " (active)" : ""}
        </option>
      ))}
    </select>
  );
}
