// TSX smells: conditional rendering past the bands, a stub marker in a JSX comment, and a
// handler that swallows its exception. Three units, under the cohesion floor.

import { Badge, Spinner } from './widgets';

interface User {
    id: number;
    name: string;
    email?: string;
}

interface Order {
    id: number;
    owner: number;
    paid: boolean;
    shipped: boolean;
    total: number;
}

interface StatusProps {
    user?: User;
    order?: Order;
    loading: boolean;
    error?: Error;
    compact: boolean;
    admin: boolean;
}

// deadhead-expect: cyclomatic, cognitive_complexity, boolean_complexity
export function StatusPanel({ user, order, loading, error, compact, admin }: StatusProps) {
    return (
        <section>
            {loading ? <Spinner /> : null}
            {error ? <p>{error.message}</p> : <p>ready</p>}
            {user ? <h2>{user.name}</h2> : <h2>guest</h2>}
            {user && user.email ? <a href={user.email}>mail</a> : null}
            {order ? <span>{order.id}</span> : <span>none</span>}
            {order && order.paid ? <em>paid</em> : <em>due</em>}
            {order && order.shipped ? <em>shipped</em> : null}
            {compact ? null : <footer>{order ? order.total : 0}</footer>}
            {admin ? <button>edit</button> : null}
            {admin && order ? <button>refund</button> : null}
            {user && order && user.id === order.owner ? <i>yours</i> : null}
            {admin && user && order && !compact && !loading && !error && <Badge />}
        </section>
    );
}

export function Draft() {
    return (
        <article>
            {/* deadhead-expect: stub_marker */}
            {/* TODO: render the saved draft once the store exposes it */}
        </article>
    );
}

export function SaveButton({ onSave }: { onSave: () => void }) {
    const save = (): void => {
        try {
            onSave();
            // deadhead-expect: empty_catch, swallowed_handler
        } catch (e) {
        }
    };
    return <button onClick={save}>save</button>;
}
