import { useEffect, useRef, useState, type PointerEvent } from "react";
import type { WaveformPeak } from "../../types";

interface WaveformCanvasProps {
  peaks: WaveformPeak[];
  durationSeconds: number;
  viewStart: number;
  viewEnd: number;
  playhead: number;
  selectionStart: number | null;
  selectionEnd: number | null;
  onSeek: (seconds: number) => void;
  onSelectionChange: (start: number, end: number) => void;
}

export function WaveformCanvas({
  peaks,
  durationSeconds,
  viewStart,
  viewEnd,
  playhead,
  selectionStart,
  selectionEnd,
  onSeek,
  onSelectionChange,
}: WaveformCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const dragRef = useRef<"start" | "end" | "seek" | null>(null);
  const [canvasWidth, setCanvasWidth] = useState(640);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) {
      return undefined;
    }
    const observer = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width;
      if (width) {
        setCanvasWidth(width);
      }
    });
    observer.observe(canvas);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) {
      return;
    }
    const width = Math.max(1, canvasWidth);
    const height = 180;
    const ratio = window.devicePixelRatio || 1;
    canvas.width = Math.floor(width * ratio);
    canvas.height = Math.floor(height * ratio);
    canvas.style.width = "100%";
    canvas.style.height = `${height}px`;
    const ctx = canvas.getContext("2d");
    if (!ctx) {
      return;
    }
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    const styles = getComputedStyle(document.documentElement);
    const bg = styles.getPropertyValue("--bg-subtle").trim() || "#f5f5f5";
    const accent = styles.getPropertyValue("--accent").trim() || "#0078d4";
    const text = styles.getPropertyValue("--text-muted").trim() || "#5d5d5d";
    ctx.fillStyle = bg;
    ctx.fillRect(0, 0, width, height);

    const span = Math.max(0.001, viewEnd - viewStart);
    const mid = height / 2;
    ctx.strokeStyle = accent;
    ctx.beginPath();
    peaks.forEach((peak, index) => {
      const x = (index / Math.max(1, peaks.length - 1)) * width;
      const yMax = mid - peak.max * (mid - 8);
      const yMin = mid - peak.min * (mid - 8);
      ctx.moveTo(x, yMax);
      ctx.lineTo(x, yMin);
    });
    ctx.stroke();

    if (selectionStart != null && selectionEnd != null && selectionEnd > selectionStart) {
      const x1 = ((selectionStart - viewStart) / span) * width;
      const x2 = ((selectionEnd - viewStart) / span) * width;
      ctx.fillStyle = "rgba(0, 120, 212, 0.18)";
      ctx.fillRect(x1, 0, Math.max(1, x2 - x1), height);
      ctx.fillStyle = accent;
      ctx.fillRect(x1 - 1, 0, 2, height);
      ctx.fillRect(x2 - 1, 0, 2, height);
    }

    const playX = ((playhead - viewStart) / span) * width;
    ctx.strokeStyle = "#c42b1c";
    ctx.beginPath();
    ctx.moveTo(playX, 0);
    ctx.lineTo(playX, height);
    ctx.stroke();

    ctx.fillStyle = text;
    ctx.font = "12px Segoe UI, sans-serif";
    ctx.fillText(formatTime(viewStart), 8, height - 8);
    const endLabel = formatTime(viewEnd);
    ctx.fillText(endLabel, width - ctx.measureText(endLabel).width - 8, height - 8);
  }, [peaks, viewStart, viewEnd, playhead, selectionStart, selectionEnd, canvasWidth]);

  function timeFromEvent(event: PointerEvent<HTMLCanvasElement>): number {
    const canvas = canvasRef.current;
    if (!canvas) {
      return viewStart;
    }
    const rect = canvas.getBoundingClientRect();
    const ratio = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
    return viewStart + ratio * Math.max(0.001, viewEnd - viewStart);
  }

  return (
    <canvas
      ref={canvasRef}
      className="waveform-canvas"
      role="img"
      aria-label={`Waveform from ${formatTime(viewStart)} to ${formatTime(viewEnd)}, duration ${formatTime(durationSeconds)}`}
      onPointerDown={(event) => {
        const time = timeFromEvent(event);
        const near = 0.04 * Math.max(0.001, viewEnd - viewStart);
        if (selectionStart != null && Math.abs(time - selectionStart) <= near) {
          dragRef.current = "start";
        } else if (selectionEnd != null && Math.abs(time - selectionEnd) <= near) {
          dragRef.current = "end";
        } else {
          dragRef.current = "seek";
          onSelectionChange(time, time);
          onSeek(time);
        }
        event.currentTarget.setPointerCapture(event.pointerId);
      }}
      onPointerMove={(event) => {
        if (!dragRef.current) {
          return;
        }
        const time = Math.min(durationSeconds, Math.max(0, timeFromEvent(event)));
        if (dragRef.current === "seek") {
          const start = Math.min(selectionStart ?? time, time);
          const end = Math.max(selectionStart ?? time, time);
          onSelectionChange(start, end);
          return;
        }
        if (dragRef.current === "start") {
          onSelectionChange(Math.min(time, selectionEnd ?? time), selectionEnd ?? time);
        } else {
          onSelectionChange(selectionStart ?? time, Math.max(time, selectionStart ?? time));
        }
      }}
      onPointerUp={() => {
        dragRef.current = null;
      }}
    />
  );
}

export function formatTime(seconds: number): string {
  const clamped = Math.max(0, seconds);
  const minutes = Math.floor(clamped / 60);
  const rest = clamped - minutes * 60;
  return `${minutes}:${rest.toFixed(2).padStart(5, "0")}`;
}
