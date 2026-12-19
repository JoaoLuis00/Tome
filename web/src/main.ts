import { mount } from 'svelte';
import './styles/tokens.css';
import './styles.css';
import './styles/research.css';
import './styles/primitives.css';
import './styles/trial-intelligence.css';
import './styles/target-biology.css';
import './styles/clinical-evidence.css';
import './styles/moa-alpha.css';
import './styles/forensics.css';
import './styles/phase9a.css';
import './styles/phase9b.css';
import './styles/phase9c.css';
import './styles/workspace.css';
import './styles/archival.css';
import './styles/command-palette.css';
import App from './App.svelte';

const target = document.getElementById('app');
if (!target) {
  throw new Error('Missing #app mount point');
}

mount(App, { target });

if (import.meta.env.DEV) {
  void import('./dev/mountDevIssues').then(({ mountDevIssues }) => {
    mountDevIssues();
  });
}
