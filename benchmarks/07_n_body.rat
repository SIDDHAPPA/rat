# N-body: planets that pull each other, with floating point numbers.
import math


class Body:
    def __init__(self, name: str, pos: list[float], vel: list[float], mass: float) -> None:
        self.name: str = name
        self.x: float = pos[0]
        self.y: float = pos[1]
        self.z: float = pos[2]
        self.vx: float = vel[0] * 365.24
        self.vy: float = vel[1] * 365.24
        self.vz: float = vel[2] * 365.24
        self.mass: float = mass * 4.0 * math.pi * math.pi


def energy(bodies: list[Body]) -> float:
    e = 0.0
    for i in range(len(bodies)):
        a = bodies[i]
        e += 0.5 * a.mass * (a.vx * a.vx + a.vy * a.vy + a.vz * a.vz)
        for j in range(i + 1, len(bodies)):
            b = bodies[j]
            dx = a.x - b.x
            dy = a.y - b.y
            dz = a.z - b.z
            e -= a.mass * b.mass / math.sqrt(dx * dx + dy * dy + dz * dz)
    return e


def step(bodies: list[Body], dt: float) -> None:
    n = len(bodies)
    for i in range(n):
        for j in range(i + 1, n):
            dx = bodies[i].x - bodies[j].x
            dy = bodies[i].y - bodies[j].y
            dz = bodies[i].z - bodies[j].z
            d2 = dx * dx + dy * dy + dz * dz
            mag = dt / (d2 * math.sqrt(d2))
            mi = bodies[i].mass * mag
            mj = bodies[j].mass * mag
            bodies[i].vx -= dx * mj
            bodies[i].vy -= dy * mj
            bodies[i].vz -= dz * mj
            bodies[j].vx += dx * mi
            bodies[j].vy += dy * mi
            bodies[j].vz += dz * mi
    for i in range(n):
        bodies[i].x += dt * bodies[i].vx
        bodies[i].y += dt * bodies[i].vy
        bodies[i].z += dt * bodies[i].vz


def main() -> None:
    bodies = [
        Body("Sun", [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], 1.0),
        Body("Jupiter", [4.84143144246472090, -1.16032004402742839, -0.103622044471123109],
             [0.00166007664274403694, 0.00769901118419740425, -0.0000690460016972063023], 0.000954791938424326609),
        Body("Saturn", [8.34336671824457987, 4.12479856412430479, -0.403523417114321381],
             [-0.00276742510726411831, 0.00499852801234917238, 0.0000230417297573763929], 0.000285885980666130812),
        Body("Uranus", [12.8943695621391310, -15.1111514016986312, -0.223307578892655734],
             [0.00296460137564761618, 0.00237847173959480950, -0.0000296589568540237556], 0.0000436624404335156298),
        Body("Neptune", [15.3796971148509165, -25.9193146099879641, 0.179258772950371181],
             [0.00268067772490389322, 0.00162824170038242295, -0.0000951592254519715870], 0.0000515138902046611451),
    ]
    print(f"energy before: {energy(bodies):.9f}")
    for _ in range(300000):
        step(bodies, 0.01)
    print(f"energy after:  {energy(bodies):.9f}")
    for b in bodies:
        print(f"  {b.name:<8} {b.x:12.6f} {b.y:12.6f} {b.z:12.6f}")


main()
