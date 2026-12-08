// Browser entry for friends who open a table's link (served by the host's
// Commander Lab, core/src/lan.rs): join with a pasted decklist and play.

import './app.css';
import { mount } from 'svelte';
import Guest from './Guest.svelte';

export default mount(Guest, { target: document.getElementById('app')! });
