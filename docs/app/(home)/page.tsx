import Link from 'next/link';

export default function HomePage() {
  return (
    <div className="home">
      <h1 className="wordmark">SUPERB</h1>
      <p>
        An open source Rust SDK for building DAWs and audio plugins.
        <br />
        Bring your own user interface, or draw it in React.
      </p>
      <div className="home-links">
        <Link href="/docs/quick-start">Quick start</Link>
        <Link href="/docs">Read the docs</Link>
      </div>
    </div>
  );
}
