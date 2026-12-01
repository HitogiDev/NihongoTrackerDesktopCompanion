// Registered once for every chart. Only the Charts tab imports this folder, so
// Chart.js stays in that screen's chunk.
import {
  ArcElement, BarElement, CategoryScale, Chart, Filler, Legend, LinearScale, LineElement,
  PointElement, Title, Tooltip,
} from 'chart.js';
import zoomPlugin from 'chartjs-plugin-zoom';

Chart.register(
  ArcElement, BarElement, CategoryScale, Filler, Legend, LinearScale, LineElement,
  PointElement, Title, Tooltip, zoomPlugin,
);

/** Wheel and pinch zoom, as on the web. */
export const ZOOM = {
  wheel: { enabled: true },
  pinch: { enabled: true },
  onZoomComplete: ({ chart }: { chart: Chart }) => chart.update('none'),
};
