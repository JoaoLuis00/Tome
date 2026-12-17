import { mount } from 'svelte';
import './devIssues.css';
import { installErrorTracker } from './capture';
import DevIssuesOverlay from './DevIssuesOverlay.svelte';

let mounted = false;

export function mountDevIssues(): void {
  if (mounted || typeof document === 'undefined') return;
  mounted = true;

  installErrorTracker();

  let root = document.getElementById('tome-dev-issues-root');
  if (!root) {
    root = document.createElement('div');
    root.id = 'tome-dev-issues-root';
    document.body.appendChild(root);
  }

  mount(DevIssuesOverlay, { target: root });
}
