! Applies a spectral filter to sampled signals.
! Aplica um filtro espectral a sinais amostrados.
module spectral_module
  implicit none
contains
  pure function spectral_dot(a, b) result(res)
    real, intent(in) :: a(:), b(:)
    real :: res
    integer :: i
    res = 0.0
    do i = 1, size(a)
      res = res + a(i) * b(i)
    end do
  end function

  subroutine spectral_solve(n, rhs)
    integer, intent(in) :: n
    real, intent(inout) :: rhs(:)
    integer :: i
    do i = 1, n
      rhs(i) = rhs(i) * 0.5 + real(i)
    end do
    do i = 1, 120
      rhs(i) = rhs(i) + real(i)
    end do
  end subroutine
end module
