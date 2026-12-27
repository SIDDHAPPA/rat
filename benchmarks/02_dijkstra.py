# Dijkstra's shortest paths with a heap, on a random graph.
import heapq


def make_graph(nodes: int, edges: int) -> list[list[tuple[int, int]]]:
    graph: list[list[tuple[int, int]]] = [[] for _ in range(nodes)]
    seed = 42
    for i in range(nodes - 1):
        graph[i].append((i + 1, 1000))
    for _ in range(edges):
        seed = (seed * 1103515245 + 12345) % 2147483648
        a = seed // 7 % nodes
        seed = (seed * 1103515245 + 12345) % 2147483648
        b = seed // 7 % nodes
        seed = (seed * 1103515245 + 12345) % 2147483648
        weight = seed // 7 % 100 + 1
        graph[a].append((b, weight))
        graph[b].append((a, weight))
    return graph


def dijkstra(graph: list[list[tuple[int, int]]], start: int) -> tuple[list[int], list[int]]:
    far = 10 ** 15
    dist = [far] * len(graph)
    before = [-1] * len(graph)
    dist[start] = 0
    heap = [(0, start)]
    while len(heap) > 0:
        d, node = heapq.heappop(heap)
        if d > dist[node]:
            continue
        for other, weight in graph[node]:
            new = d + weight
            if new < dist[other]:
                dist[other] = new
                before[other] = node
                heapq.heappush(heap, (new, other))
    return dist, before


def path_to(before: list[int], end: int) -> list[int]:
    path = [end]
    while before[path[-1]] != -1:
        path.append(before[path[-1]])
    path.reverse()
    return path


def main() -> None:
    graph = make_graph(100000, 400000)
    for start in [0, 777, 31415]:
        dist, before = dijkstra(graph, start)
        print(f"from {start}: farthest={max(dist)} total={sum(dist)}")
        print("  path to 99999:", path_to(before, 99999))


main()
