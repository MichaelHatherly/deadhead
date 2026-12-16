// A near-miss pair: the same shape bar one extra statement, clearing the similarity
// threshold without being exact.

public struct RenderOps {
    // deadhead-expect: near_duplicate
    public func renderLeft(_ node: Node, _ depth: Int) -> String {
        let pad = repeated("  ", depth)
        let label = pad + node.name
        let children = node.kids
        var lines = listOf(label)
        for i in 0..<node.count {
            lines.push(renderLeft(children[i], depth + 1))
        }
        return join(lines, "\n")
    }

    // deadhead-expect: near_duplicate
    public func renderRight(_ node: Node, _ depth: Int) -> String {
        let pad = repeated("  ", depth)
        let label = pad + node.title
        let children = node.kids
        var lines = listOf(label)
        for i in 0..<node.count {
            lines.push(renderRight(children[i], depth + 1))
        }
        sortLines(lines)
        return join(lines, "\n")
    }
}
